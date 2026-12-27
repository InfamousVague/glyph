//! What a message on Telegram says: its words, whom they name, and the files in it. The lines that Telegram itself puts in
//! a chat, and kinds of message that no screen shows, are said in English words, as they always were.
use super::telegram::Telegram;
use super::*;
use crate::linked::whole;

/// The widest a picture is brought down.
const WIDEST: i64 = 1280;

/// A message's content, read.
#[derive(Default)]
pub struct Content {
    pub text: String,
    /// It is Telegram's own line about something that happened.
    pub is_event: bool,
    pub media: Vec<Json>,
    /// Those its words name, as [`Message::words`] has them.
    pub entities: Vec<Json>,
    /// Files of it that are on this device: what each is brought down by, and where it is.
    pub here: Vec<(Json, String)>,
}

/// The library's name for what kind of thing something is.
pub fn kind_of(it: Option<&Json>) -> &str {
    it.and_then(|it| it.get_str("@type")).unwrap_or_default()
}
/// What is some steps down in it.
pub fn at<'a>(it: &'a Json, path: &[&str]) -> Option<&'a Json> {
    path.iter().try_fold(it, |it, key| it.get(key))
}
pub fn full_name(user: &Json) -> String {
    let names = [word(user.get("first_name")), word(user.get("last_name"))];
    let names: Vec<&str> = names.iter().map(String::as_str).filter(|it| !units::trim(it).is_empty()).collect();
    units::trim(&names.join(" ")).into()
}

// --- files

/// What a file is brought down by.
pub fn pointer(file: i64) -> Json {
    json!({"id": file})
}
/// Where a file is on this device. Empty while it isn't, or not the whole of it.
pub fn path(file: &Json) -> String {
    let is_here = flag(at(file, &["local", "is_downloading_completed"]));
    if is_here { word(at(file, &["local", "path"])) } else { String::new() }
}
pub fn local_file(path: &str) -> Json {
    json!({"@type": "inputFileLocal", "path": path})
}

/// The file in a message, `kind` as this app has it, whatever the library says it is written as.
fn media(content: &Json, here: &mut Vec<(Json, String)>) -> Option<Json> {
    // Where the whole of it is, where its file is in that, what it is, and how it is written unless that is said.
    let (of, file, kind, mime) = match kind_of(Some(content)) {
        "messagePhoto" => {
            let sizes = at(content, &["photo", "sizes"])?.list()?;
            let fits = |it: &&Json| whole(it.get("width")).unwrap_or(0) <= WIDEST;
            (sizes.iter().rfind(fits).or(sizes.last())?, "photo", MediaKind::Photo, "image/jpeg")
        }
        "messageVideo" => (content.get("video")?, "video", MediaKind::Video, "video/mp4"),
        "messageAnimation" => (content.get("animation")?, "animation", MediaKind::Video, "video/mp4"),
        "messageVideoNote" => (content.get("video_note")?, "video", MediaKind::Video, "video/mp4"),
        // One that moves is told of in words.
        "messageSticker" if kind_of(at(content, &["sticker", "format"])) == "stickerFormatWebp" => {
            (content.get("sticker")?, "sticker", MediaKind::Sticker, "image/webp")
        }
        "messageDocument" => (content.get("document")?, "document", MediaKind::File, ""),
        "messageAudio" => (content.get("audio")?, "audio", MediaKind::Audio, "audio/mpeg"),
        "messageVoiceNote" => (content.get("voice_note")?, "voice", MediaKind::Audio, "audio/ogg"),
        _ => return None,
    };
    let mut seen = |file: &Json| {
        let pointer = pointer(whole(file.get("id"))?);
        let path = path(file);
        if !path.is_empty() {
            here.push((pointer.clone(), path));
        }
        Some(pointer)
    };
    let file = of.get(file)?;
    let number = |key: &str| whole(of.get(key)).unwrap_or(0);
    let said = word(of.get("mime_type"));
    let is_sticker = kind == MediaKind::Sticker;
    let side = number("length");
    let size = whole(file.get("size")).filter(|it| *it > 0).or(whole(file.get("expected_size"))).unwrap_or(0);
    let mut one = json!({
        "pointer": seen(file)?, "mime": if MediaKind::of(&said, is_sticker) == kind { said.as_str() } else { mime }, "size": size,
        "width": number("width").max(side), "height": number("height").max(side), "seconds": number("duration"), "sticker": is_sticker,
    })
    .into_map();
    let title = Some(word(of.get("title"))).filter(|it| kind == MediaKind::Audio && !units::trim(it).is_empty());
    let name = if kind_of(Some(content)) == "messageVoiceNote" { "Voice message".into() } else { title.unwrap_or(word(of.get("file_name"))) };
    put(&mut one, "name", Some(name).filter(|it| !it.is_empty()));
    put(&mut one, "still", at(of, &["thumbnail", "file"]).and_then(seen).map(|it| json!({"pointer": it})));
    Some(one.into())
}

// --- words

/// A message's content. `from` wrote it, and `mine` is whether that is the account.
pub fn read(telegram: &Telegram, content: &Json, from: Option<i64>, mine: bool) -> Content {
    let mut it = Content::default();
    if let Some(event) = event(telegram, content, from, mine) {
        (it.text, it.is_event) = (event, true);
        return it;
    }
    it.media.extend(media(content, &mut it.here));
    it.text = if it.media.is_empty() { words(content) } else { caption(content) };
    it.entities = mentions(content, &it.text);
    it
}

/// A message as the line of its chat: its words, or else what it has in place of them; and whether it is Telegram's own.
pub fn line(telegram: &Telegram, message: &Json) -> (String, Option<MediaKind>, bool) {
    let from = whole(at(message, &["sender_id", "user_id"]));
    let it = read(telegram, message.get("content").unwrap_or(&Json::Null), from, flag(message.get("is_outgoing")));
    let kind = it.media.first().filter(|_| it.text.is_empty());
    let kind = kind.map(|it| MediaKind::of(&word(it.get("mime")), flag(it.get("sticker"))));
    (it.text, kind, it.is_event)
}

fn caption(content: &Json) -> String {
    units::trim(&word(at(content, &["caption", "text"]))).into()
}

/// The words of a message with no file that can be shown.
fn words(content: &Json) -> String {
    let captioned = |what: &str| Some(caption(content)).filter(|it| !it.is_empty()).map_or(what.into(), |it| format!("{what}: {it}"));
    let trimmed = |it: String| units::trim(&it).to_owned();
    let title = |it: Option<&Json>| word(it);
    match kind_of(Some(content)) {
        "messageText" => word(at(content, &["text", "text"])),
        "messagePhoto" => captioned("Photo"),
        "messageVideo" => captioned("Video"),
        "messageAnimation" => captioned("GIF"),
        "messageDocument" => captioned("File"),
        "messageAudio" => captioned("Audio"),
        "messageVoiceNote" => captioned("Voice message"),
        "messagePaidMedia" => captioned("Paid photo or video"),
        "messageVideoNote" => "Video message".into(),
        "messageSticker" => trimmed(format!("{} Sticker", word(at(content, &["sticker", "emoji"])))),
        "messageLocation" | "messageVenue" => "Location".into(),
        "messageContact" => "Contact".into(),
        "messagePoll" => "Poll".into(),
        "messageCall" => "Call".into(),
        "messageDice" => Some(word(content.get("emoji"))).filter(|it| !it.is_empty()).unwrap_or("🎲".into()),
        "messageGame" => trimmed(format!("Game: {}", title(at(content, &["game", "title"])))),
        "messageInvoice" => trimmed(format!("Invoice: {}", title(content.get("title").or(at(content, &["product_info", "title"]))))),
        "messageStory" => "Story".into(),
        "messageGiveaway" | "messageGiveawayWinners" | "messageGiveawayCompleted" | "messageGiveawayCreated" => "Giveaway".into(),
        "messageExpiredPhoto" => "Photo (no longer available)".into(),
        "messageExpiredVideo" => "Video (no longer available)".into(),
        "messageExpiredVideoNote" | "messageExpiredVoiceNote" => "Message (no longer available)".into(),
        "messageChecklist" => "Checklist".into(),
        _ => "A kind of message Uplink can't show yet: open Telegram to see it".into(),
    }
}

/// Telegram's own line about something that happened in a chat. None for anything a person wrote.
fn event(telegram: &Telegram, content: &Json, from: Option<i64>, mine: bool) -> Option<String> {
    let who = |id: Option<i64>| if mine && id.is_some() && id == from { "You" } else { telegram.called(id) };
    let by = if mine { "You" } else { who(from) };
    let of = |key: &str| word(content.get(key));
    let number = |key: &str| whole(content.get(key));
    let ids = |key: &str| content.get(key).and_then(Json::list).unwrap_or_default().iter().filter_map(|it| whole(Some(it))).collect::<Vec<_>>();
    let names = |all: &[i64]| all.iter().map(|it| who(Some(*it))).collect::<Vec<_>>().join(", ");
    Some(match kind_of(Some(content)) {
        "messageChatAddMembers" => match &ids("member_user_ids")[..] {
            [one] if Some(*one) == from => format!("{by} joined the group"),
            all => format!("{by} added {}", names(all)),
        },
        "messageChatJoinByLink" => format!("{by} joined with an invite link"),
        "messageChatJoinByRequest" => format!("{by} joined the group"),
        "messageChatDeleteMember" if number("user_id") == from => format!("{by} left the group"),
        "messageChatDeleteMember" => format!("{by} removed {}", who(number("user_id"))),
        "messageBasicGroupChatCreate" | "messageSupergroupChatCreate" => format!("{by} made the group \"{}\"", of("title")),
        "messageChatChangeTitle" => format!("{by} renamed the group \"{}\"", of("title")),
        "messageChatChangePhoto" => format!("{by} changed the group's picture"),
        "messageChatDeletePhoto" => format!("{by} took away the group's picture"),
        "messagePinMessage" => format!("{by} pinned a message"),
        "messageChatUpgradeTo" | "messageChatUpgradeFrom" => "The group became a supergroup".into(),
        "messageScreenshotTaken" => format!("{by} took a screenshot"),
        "messageContactRegistered" => format!("{by} joined Telegram"),
        "messageChatSetMessageAutoDeleteTime" => {
            format!("{by} turned {} disappearing messages", if number("message_auto_delete_time") > Some(0) { "on" } else { "off" })
        }
        "messageVideoChatStarted" => format!("{by} started a video chat"),
        "messageVideoChatEnded" => "The video chat ended".into(),
        "messageVideoChatScheduled" => format!("{by} scheduled a video chat"),
        "messageInviteVideoChatParticipants" => format!("{by} invited {} to the video chat", names(&ids("user_ids"))),
        "messageForumTopicCreated" => format!("{by} made the topic \"{}\"", of("name")),
        "messageForumTopicEdited" | "messageForumTopicIsClosedToggled" | "messageForumTopicIsHiddenToggled" => format!("{by} changed a topic"),
        "messageChatSetTheme" | "messageChatSetBackground" => format!("{by} changed the chat's look"),
        "messageChatBoost" => format!("{by} boosted the group"),
        "messageGameScore" => units::trim(&format!("{by} scored {}", of("score"))).into(),
        "messageGift" | "messageGiftedPremium" | "messagePremiumGiftCode" | "messageGiftedStars" => format!("{by} sent a gift"),
        "messageCustomServiceAction" => of("text"),
        "messageProximityAlertTriggered" => "Someone came near".into(),
        "messageChatShared" | "messageUsersShared" => format!("{by} shared a contact"),
        "messageBotWriteAccessAllowed" => "You allowed the bot to write to you".into(),
        "messageWebAppDataSent" | "messageWebAppDataReceived" => "Data sent from a web app".into(),
        _ => return None,
    })
}

/// Those that `shown` names, which is a message's words as they were written, or those without the gaps around them and
/// maybe with what it is before them. The library counts places in UTF-16 units of the words as they were written.
fn mentions(content: &Json, shown: &str) -> Vec<Json> {
    let written = content.get(if kind_of(Some(content)) == "messageText" { "text" } else { "caption" });
    let raw = word(written.and_then(|it| it.get("text")));
    let all = written.and_then(|it| it.get("entities")?.list()).unwrap_or_default();
    let trimmed = units::trim(&raw);
    if all.is_empty() || trimmed.is_empty() || (shown != raw && !shown.ends_with(trimmed)) {
        return Vec::new();
    }
    let raw_units: Vec<u16> = raw.encode_utf16().collect();
    let lead = (raw_units.len() - units::length(units::trim_start(&raw))) as i64;
    let base = if shown == raw { 0 } else { units::length(shown) as i64 - units::length(trimmed) as i64 - lead };
    // One that lies in the gaps comes to stand outside, and is left out as the message is shown.
    let one = |it: &Json| {
        let (offset, long) = (whole(it.get("offset"))?, whole(it.get("length"))?);
        let over = raw_units.get(usize::try_from(offset).ok()?..usize::try_from(offset.checked_add(long)?).ok()?)?;
        let start = base + offset;
        match kind_of(it.get("type")) {
            "textEntityTypeMention" => Some((start, json!({"start": start, "length": long, "user": String::from_utf16_lossy(over)}))),
            "textEntityTypeMentionName" => {
                let user = whole(at(it, &["type", "user_id"]))?.to_string();
                Some((start, json!({"start": start, "length": long, "user": user, "named": true})))
            }
            _ => None,
        }
    };
    let mut all: Vec<_> = all.iter().filter_map(one).collect();
    all.sort_by_key(|it| it.0);
    all.into_iter().map(|it| it.1).collect()
}

/// The reactions on a message, by how many gave each. One that only Telegram's own apps can show is left out.
pub fn reactions(interaction: &Json) -> Vec<Json> {
    let one = |it: &Json| {
        let emoji = word(at(it, &["type", "emoji"]));
        let count = whole(it.get("total_count")).unwrap_or(1);
        (kind_of(it.get("type")) == "reactionTypeEmoji").then(|| json!({"emoji": emoji, "count": count, "mine": flag(it.get("is_chosen"))}))
    };
    at(interaction, &["reactions", "reactions"]).and_then(Json::list).unwrap_or_default().iter().filter_map(one).collect()
}

// --- what is sent

fn formatted(text: &str) -> Json {
    json!({"@type": "formattedText", "text": text})
}
pub fn words_to_send(text: &str) -> Json {
    json!({"@type": "inputMessageText", "text": formatted(text)})
}
/// A file, sent as what its name says it is.
pub fn file_to_send(path: &str, text: &str, is_voice: bool, is_sticker: bool) -> Json {
    let ending = path.rsplit('.').next().unwrap_or_default().to_lowercase();
    if is_sticker && ending == "webp" && path.len() > ending.len() {
        return json!({"@type": "inputMessageSticker", "sticker": local_file(path), "width": 512, "height": 512});
    }
    let (kind, key) = match ending.as_str() {
        _ if is_voice => ("inputMessageAudio", "audio"),
        "jpg" | "jpeg" | "png" | "webp" | "heic" | "heif" | "bmp" => ("inputMessagePhoto", "photo"),
        "gif" => ("inputMessageAnimation", "animation"),
        "mp4" | "mov" | "m4v" | "webm" | "mkv" | "3gp" => ("inputMessageVideo", "video"),
        _ => ("inputMessageDocument", "document"),
    };
    let mut it = with(json!({"@type": kind}), key, local_file(path)).into_map();
    put(&mut it, "title", Some("Voice message").filter(|_| is_voice));
    put(&mut it, "supports_streaming", Some(true).filter(|_| key == "video"));
    put(&mut it, "caption", Some(formatted(text)).filter(|_| !text.is_empty()));
    it.into()
}
