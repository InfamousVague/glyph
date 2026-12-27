//! Decisions a phone also needs when no page of the app is running.
use super::NoticeLine;
use crate::json::Json;
use crate::strangers::{hushes_text, sign_in_code};
use crate::texts::adapter::{SmsMember, sms_google_group};
use crate::texts::local::android_space;
use crate::texts::page::sms_phone_label;
use crate::time::MINUTE;
use crate::{calls, names, wire};

names! {
    pub enum NoticeTone { Message, Activity, Problem }
    pub enum TextNotice { Ignore, Open, Clear, Held, Bubble, Show }
    pub enum PhoneTap { Chat, Reply, Copy, Read }
    pub enum PhoneLockChange { Ignore, Refresh, Open, Close }
    pub enum PeekAction { Reset, Wait, Settle, Fetch }
}

wire! {
    pub struct PhoneRecipient {
        pub address: String,
        pub group: Option<String>,
        pub name: Option<String>,
        pub business: Option<String>,
        pub stand_in: bool,
        pub known: bool,
    }
    pub struct PhoneConversation {
        pub title: String,
        pub group: bool,
        pub google_group: bool,
        pub strangers: bool,
        pub reply: bool,
    }
    pub struct PhoneLineState {
        pub outgoing: bool,
        pub read: bool,
    }
    pub struct PhoneNoticeRoute {
        pub tag: Option<String>,
        pub redraw: bool,
        pub bubble: bool,
    }
    pub struct PhoneChime {
        pub notify: bool,
        pub sound: bool,
        pub callsign: bool,
    }
    pub struct PhoneButton {
        pub tap: PhoneTap,
        pub action: String,
        pub words: Option<String>,
        pub wake: bool,
    }
    pub struct PhoneChatAction {
        pub action: String,
        pub thread: i64,
        pub words: Option<String>,
    }
    pub struct TextAlert<'a> {
        pub thread: i64,
        pub open: bool,
        pub muted: bool,
        pub bubble: bool,
        pub latest: Option<&'a str>,
        pub hush: &'a str,
        pub senders: Vec<&'a str>,
        pub stranger: bool,
    }
    pub struct RecentCode {
        pub code: String,
        pub at: i64,
    }
}

calls! {
    now {
        pub fn inbox_tone(key: &str) -> NoticeTone {
            match key.split(':').next() {
                Some("space" | "circle" | "snooze") => NoticeTone::Activity,
                Some("account") => NoticeTone::Problem,
                _ => NoticeTone::Message,
            }
        }

        /// The preview setting and state of this process. A widget may outlive the process.
        pub fn notice_preview(enabled: bool, lock: &str, unlocked: bool, widget: bool, now: i64) -> bool {
            enabled && match lock {
                "" => true,
                "open" => unlocked,
                _ => !widget && lock.parse::<i64>().is_ok_and(|until|now<until),
            }
        }

        /// A saved "open" alone is never an unlock in a new process.
        pub fn phone_lock_change(name: &str, value: Option<&str>) -> PhoneLockChange {
            match name {
                "app_lock_hide" if value == Some("open") => PhoneLockChange::Open,
                "app_lock_hide" => PhoneLockChange::Close,
                "notif_preview" => PhoneLockChange::Refresh,
                _ => PhoneLockChange::Ignore,
            }
        }
        pub fn phone_pin(lock: &str) -> bool { !lock.is_empty() }
        pub fn phone_previews(setting: Option<&str>, lock: &str, unlocked: bool, widget: bool, now: i64) -> bool {
            notice_preview(setting.unwrap_or("on") == "on", lock, unlocked, widget, now)
        }
        /// Interpret a launcher or watch action before the phone reads a thread or starts a service.
        pub fn phone_button(action: &str, thread: i64, input: Option<&str>, code: Option<&str>, front: bool) -> Option<PhoneButton> {
            if thread == -1 || (thread < 0 && action != "ghost.REPLY") { return None; }
            let reply = || {
                let button = super::menu::notice_button("reply", input?.trim_matches(android_space));
                (button.action == super::menu::ButtonAction::Reply).then_some(button.reply)
            };
            use PhoneTap::*;
            let (tap, name, words) = match action {
                "ghost.CHAT_REPLY" => (Chat, "reply", Some(reply()?)),
                "ghost.CHAT_READ" => (Chat, "read", None),
                "ghost.CHAT_MUTE" => (Chat, "mute", None),
                "ghost.REPLY" => (Reply, "", Some(reply()?)),
                "ghost.READ" => (Read, "", None),
                "ghost.COPY" => (Copy, "", Some(code?.into())),
                _ => return None,
            };
            Some(PhoneButton { tap, action: name.into(), words, wake: tap == Chat && !front })
        }
        /// Keep the queue written by earlier Android versions, including its order and absent text fields.
        pub fn phone_queue(kept: &str, action: &str, thread: i64, words: Option<&str>) -> String {
            let mut list = match Json::read(kept) {
                Some(Json::List(all)) => all,
                _ => Vec::new(),
            };
            if list.len() < 50 {
                let mut row = crate::json::Map::default();
                row.set("type", "chatAction");
                row.set("do", action);
                row.set("thread", thread);
                if let Some(words) = words { row.set("text", words); }
                list.push(Json::Map(row));
            }
            Json::List(list).to_string()
        }
        pub fn phone_queued(kept: &str) -> Vec<PhoneChatAction> {
            let Some(Json::List(all)) = Json::read(kept) else { return Vec::new() };
            all.into_iter().filter(|row| row.map().is_some()).map(|row| PhoneChatAction {
                action: row.get_text("do").unwrap_or_default(),
                thread: row.get("thread").and_then(|it| it.whole().or_else(|| it.str()?.parse().ok())).unwrap_or(-1),
                words: row.get_text("text"),
            }).collect()
        }
        pub fn phone_code(enabled: Option<&str>, previews: bool, body: &str) -> Option<String> {
            if !previews || enabled == Some("off") { return None; }
            sign_in_code(body)
        }
        /// A hidden preview always wins over a special row or a thumbnail.
        pub fn phone_body(body: &str, notice: Option<&str>, encrypted: bool, previews: bool, picture: bool, inbox: bool) -> String {
            if !previews { return "New message".into(); }
            let words = match notice {
                Some("key") if encrypted => "Texts with them are now encrypted.".into(),
                Some("key") => "Sent an encryption key. Open to turn encryption on.".into(),
                Some("undecryptable") => "Encrypted message".into(),
                Some("background") => "Changed the chat background".into(),
                Some(_) => body.into(),
                None => crate::text::format::plain(body),
            };
            if !words.chars().all(android_space) { return words; }
            if inbox { "New message" } else if picture { "📷 Picture" } else { "Attachment" }.into()
        }

        /// A bridge-only chat can have a single visible author and still not be a direct message.
        pub fn phone_conversation(
            thread: i64, people: Vec<PhoneRecipient>, title: Option<&str>, bridged: bool, bridge_title: Option<&str>,
        ) -> PhoneConversation {
            let title = title.or_else(|| bridge_title.filter(|s| !s.chars().all(android_space))).map(String::from).unwrap_or_else(|| {
                people.iter().map(|p| sms_phone_label(&p.address, p.name.as_deref(), p.business.as_deref())).collect::<Vec<_>>().join(", ")
            });
            let strangers = people.iter().all(|p| p.stand_in || !p.known);
            let count = people.len();
            let members = people.into_iter().map(|p| SmsMember { address: p.address, group: p.group }).collect();
            let google_group = bridged || sms_google_group(members).is_some();
            PhoneConversation { title, group: count > 1 || google_group, google_group, strangers, reply: thread >= 0 && count > 0 && !google_group }
        }
        pub fn phone_unread(newest: Vec<PhoneLineState>) -> Vec<u32> {
            newest.into_iter().enumerate().rev().filter(|(_, line)| !line.outgoing && !line.read).map(|(i, _)| i as u32).collect()
        }
        pub fn phone_notice_route(thread: i64, redraw: bool) -> PhoneNoticeRoute {
            let friend = thread >= 1 << 40;
            PhoneNoticeRoute { tag: friend.then(|| "chat".into()), redraw: redraw && !friend, bubble: !friend }
        }
        pub fn phone_chime(open: bool, previews: bool, callsign: bool, allowed: bool) -> PhoneChime {
            let custom = previews && callsign && allowed;
            PhoneChime { notify: !open, sound: custom || open && (!callsign || !previews), callsign: custom }
        }
        /// An open bubble needs an updated notification even when there is nothing for the shade.
        pub fn text_notice(alert: TextAlert) -> TextNotice {
            let TextAlert { thread, open, muted, bubble, latest, hush, senders, stranger } = alert;
            if thread == -1 { return TextNotice::Ignore; }
            if muted { return TextNotice::Held; }
            if open { return TextNotice::Open; }
            let Some(text) = latest else {return TextNotice::Clear};
            if bubble {return TextNotice::Bubble;}
            let group = senders.len()>1;
            if hushes_text(hush,thread,senders,group,stranger,text) { TextNotice::Held } else { TextNotice::Show }
        }

        pub fn quiet_text(plugin: bool, hours: bool, everyone: bool, stranger: bool, hour: u32, words: &str) -> bool {
            plugin && hours && !(7..=21).contains(&hour) && (stranger || (everyone && !urgent(words)))
        }

        /// Newest first, once each. Only the digits and time leave this call.
        pub fn recent_codes(texts: Vec<NoticeLine>, now: i64) -> Vec<RecentCode> {
            let mut texts = texts;
            texts.sort_by_key(|it|std::cmp::Reverse(it.at));
            let mut out: Vec<RecentCode> = Vec::new();
            for it in texts {
                if now.saturating_sub(it.at) >= 10*MINUTE || it.at > now.saturating_add(MINUTE) {continue;}
                if let Some(code) = sign_in_code(&it.body) && !out.iter().any(|seen|seen.code==code) {
                    out.push(RecentCode {code,at:it.at});
                    if out.len()==3 {break;}
                }
            }
            out
        }

        /// A hidden preview still has the date of the newest message.
        pub fn phone_lines(body: &str, lines: Vec<NoticeLine>, previews: bool, now: i64) -> Vec<NoticeLine> {
            if !previews {return vec![NoticeLine {body:String::new(),at:lines.last().map_or(now,|it|it.at)}];}
            if lines.is_empty() {return vec![NoticeLine {body:body.into(),at:now}];}
            lines[lines.len().saturating_sub(8)..].to_vec()
        }

        pub fn peek_friends(buddies: &str) -> bool {
            let Some(Json::List(all)) = Json::read(buddies) else {return false};
            all.iter().any(|it|matches!(it.get("s").and_then(Json::str),Some("yes"|"asked"|"invited")))
        }

        /// A running phone can settle the connection without another look only after its conversations
        /// opened. While starting or shut, a new count still needs the fetch and its generic fallback.
        pub fn peek_action(held: i32, told: i32, here: bool, running: bool, chats_open: Option<bool>) -> PeekAction {
            if held == 0 { PeekAction::Reset }
            else if here && running && chats_open == Some(true) { PeekAction::Settle }
            else if held <= told || (here && !running) { PeekAction::Wait }
            else { PeekAction::Fetch }
        }
        pub fn peek_done(elapsed: i64, since: i64, least: i64, most: i64, quiet: i64) -> bool {
            elapsed>=most || (elapsed>=least && since>=quiet)
        }
    }
}

fn urgent(words: &str) -> bool {
    let words = words.to_ascii_lowercase();
    ["urgent", "emergency", "asap", "911", "call me", "hospital", "help"].iter().any(|word| {
        words.match_indices(word).any(|(at, what)| {
            let letters = |at| words.as_bytes().get(at).is_some_and(u8::is_ascii_alphabetic);
            !letters(at.wrapping_sub(1)) && !letters(at + what.len())
        })
    })
}
