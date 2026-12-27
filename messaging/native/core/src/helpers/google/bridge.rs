//! The phone's bridge. SQL, notification handles and copies of files stay in Android.
use super::business::{GmKept, gm_business};
use super::messages::{GmCopy, gm_same_message, gm_stand_in};
use super::threads::{GmNumber, gm_group_notice, gm_notice_id, gm_number, gm_placeholder};
use crate::texts::phone::sms_contact;
use crate::time::MINUTE;
use crate::{calls, names, wire};
use std::collections::HashSet;

names! {
    pub enum GmDelivery { Unavailable, Helper, Reply, Text, Compose }
}
wire! {
    pub struct GmNoticeLine {
        pub text: String,
        pub time: i64,
        pub sender: Option<String>,
        pub address: Option<String>,
        pub outgoing: bool,
        pub mime: Option<String>,
        pub uri: Option<String>,
    }
    /// The fields Android writes immediately after the list of notification lines.
    pub struct GmNoticeHeader<'a> {
        pub shortcut: Option<&'a str>,
        pub fallback: &'a str,
        pub key: &'a str,
        pub title: Option<&'a str>,
        pub flagged: bool,
        pub known_group: bool,
        pub redacted: bool,
        pub posted: i64,
    }
    pub struct GmNotice {
        pub conversation: String,
        pub group: bool,
        pub addresses: Vec<String>,
        pub lines: Vec<GmNoticeLine>,
    }
    pub struct GmThread {
        /// The Android address to ask the provider about, if any.
        pub provider: Vec<String>,
        pub business: Option<String>,
        pub by_title: bool,
        pub fallback: i64,
    }
    pub struct GmMedia {
        pub id: i64,
        pub media: String,
        pub adopt: Option<i64>,
        pub local_only: bool,
        pub claim: bool,
    }
    pub struct GmClaim {
        pub expired: Vec<u32>,
        pub take: Option<u32>,
    }
    pub struct GmInsertion {
        pub insert: bool,
        pub update: Option<u32>,
    }
}

calls! {
    now {
        /// A conversation notification with redacted messages left out. A known group cannot be downgraded when only a single writer is visible.
        pub fn gm_notification(lines: Vec<GmNoticeLine>, header: GmNoticeHeader) -> Option<GmNotice> {
            let GmNoticeHeader { shortcut, fallback, key, title, flagged, known_group, redacted, posted } = header;
            if lines.is_empty() {
                return None;
            }
            let mut addresses = Vec::new();
            let mut seen = HashSet::new();
            let mut lines: Vec<_> = lines.into_iter().filter(|m| !redacted && m.text != "Sensitive notification content hidden").collect();
            for m in &mut lines {
                if m.time <= 0 {
                    m.time = posted
                }
                if m.outgoing {
                    m.address = None;
                    m.sender = None;
                }
                if let Some(address) = &m.address && seen.insert(address.clone()) {
                    addresses.push(address.clone());
                }
                m.mime = m.mime.take().map(|s| s.trim().to_ascii_lowercase()).filter(|s| !s.is_empty() && !s.starts_with("text/"));
                if m.mime.is_none() {
                    m.uri = None;
                } else if gm_stand_in(&m.text).is_some() {
                    m.text.clear();
                }
            }
            let senders = lines.iter().filter_map(|m| m.sender.as_deref()).collect();
            let group = gm_group_notice(flagged, senders, addresses.len() as i32, known_group);
            if !group && addresses.is_empty() && let Some(contact) = title.map(sms_contact).filter(|c| c.lookup.is_some()) {
                addresses.push(contact.main);
            }
            if !group && addresses.len() == 1 {
                for m in &mut lines {
                    if !m.outgoing && m.address.is_none() {
                        m.address = Some(addresses[0].clone());
                    }
                }
            }
            let conversation = if group { gm_notice_id(shortcut.filter(|_| flagged), key) } else { shortcut.unwrap_or(fallback).into() };
            Some(GmNotice { conversation, group, addresses, lines })
        }
        /// Where to ask Android for a direct thread. For a business either spelling leads to the same fallback number.
        pub fn gm_thread(conversation: &str, chat: GmKept, known: Vec<&str>, previous: Option<i64>) -> GmThread {
            if chat.group {
                return GmThread { provider: vec![], business: None, by_title: false, fallback: gm_number(GmNumber::Group, conversation, None) };
            }
            let business = chat.business();
            let by_title = chat.addresses.is_empty() && chat.title.as_deref().is_some_and(|t| !t.trim().is_empty());
            let (provider, key) = if let Some(key) = &business {
                let found = known.into_iter().find(|a| {
                    let info = gm_business(a);
                    info.stand_in && info.key.as_ref() == Some(key)
                });
                (found.map(String::from).into_iter().collect(), format!("business:{key}"))
            } else {
                (chat.addresses, conversation.into())
            };
            // A notification can predate the business address. Its shortcut
            // number must no longer split the business into separate threads.
            // Retain a legacy number belonging to the business itself.
            let previous = previous.filter(|held| business.is_none() || *held == super::threads::old_direct(&key));
            GmThread { provider, business, by_title, fallback: gm_number(GmNumber::Direct, &key, previous) }
        }
        /// First (newest) matching direct chat kept by the bridge.
        pub fn gm_phone_direct(addresses: Vec<&str>, chats: Vec<GmKept>) -> Option<u32> {
            let [one] = addresses.as_slice() else { return None };
            if gm_placeholder(one) {
                return None;
            }
            let phone = sms_contact(one).lookup;
            let business = gm_business(one).key;
            chats
                .iter()
                .position(|c| {
                    !c.group
                        && c.addresses.len() <= 1
                        && (c.title.as_deref() == Some(*one)
                            || business.is_some() && business == c.business()
                            || phone.is_some() && c.addresses.first().and_then(|a| sms_contact(a).lookup) == phone)
                })
                .map(|i| i as u32)
        }
        /// Next available route after any declined attempts. A send with an unknown result must not be retried.
        pub fn gm_beside(addresses: Vec<&str>, group: bool, files: bool, can_use_helper: bool, can_reply: bool, uncertain: bool) -> GmDelivery {
            if uncertain || group || addresses.is_empty() || addresses.iter().any(|a| a.starts_with('@') || gm_placeholder(a)) {
                return GmDelivery::Unavailable;
            }
            if let [one] = addresses.as_slice() {
                if can_use_helper {
                    return GmDelivery::Helper;
                }
                if !files && can_reply {
                    return GmDelivery::Reply;
                }
                if !files && sms_contact(one).lookup.is_some() {
                    return GmDelivery::Text;
                }
            }
            GmDelivery::Compose
        }
        /// A notification can repeat recent lines, or supply the actual picture for an earlier placeholder.
        pub fn gm_insert_notice(row: GmCopy, notified: Vec<GmCopy>, web: Vec<GmCopy>) -> GmInsertion {
            let ignore = GmInsertion { insert: false, update: None };
            if row.outgoing && notified.iter().any(|m| m.outgoing && m.text == row.text && m.time.abs_diff(row.time) < (2 * MINUTE) as u64) {
                return ignore;
            }
            for (i, m) in notified.iter().enumerate().filter(|(_, m)| m.time == row.time && m.outgoing == row.outgoing) {
                if row.text == m.text {
                    return ignore;
                }
                if row.media && (m.text.trim().is_empty() || gm_stand_in(&m.text).is_some()) {
                    return GmInsertion { insert: false, update: Some(i as u32) };
                }
            }
            let duplicate = web.iter().any(|m| {
                m.outgoing == row.outgoing && m.time.abs_diff(row.time) < (3 * MINUTE) as u64 && gm_same_message(&row.text, row.media, &m.text, m.media)
            });
            GmInsertion { insert: !duplicate, update: None }
        }
        /// A picture before its id is known, and when it arrives.
        pub fn gm_media(message: &str, index: u32, outgoing: bool, media: &str) -> Option<GmMedia> {
            let local_only = media.trim().is_empty();
            if !outgoing && local_only {
                return None;
            }
            let stand = format!("sent:{message}:{index}");
            let media = if local_only { stand.clone() } else { media.into() };
            let number = |id: &str| gm_number(GmNumber::Media, id, None);
            Some(GmMedia { id: number(&media), media, adopt: (outgoing && !local_only).then(|| number(&stand)), local_only, claim: outgoing })
        }
        /// Which of this conversation's sent files to use for a preview. Remove expired positions and the claimed file in one host operation.
        pub fn gm_claim_sent(times: Vec<i64>, now: i64, exists: bool) -> GmClaim {
            let mut decision = GmClaim { expired: vec![], take: None };
            if !exists {
                for (i, time) in times.into_iter().enumerate() {
                    if now.saturating_sub(time) > 5 * MINUTE {
                        decision.expired.push(i as u32);
                    } else if decision.take.is_none() {
                        decision.take = Some(i as u32);
                    }
                }
            }
            decision
        }
    }
}
