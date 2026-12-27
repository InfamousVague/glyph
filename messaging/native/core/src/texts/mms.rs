//! Which picture messages to try again. A send is never retried after the carrier accepted or refused it.
use crate::time::{DAY, MINUTE, SECOND};
use crate::{calls, wire};
use std::collections::HashSet;

wire! {
    pub struct MmsLimits {
        pub maximum: i32,
        pub voice: i32,
        pub sticker: i32,
    }
    pub struct MmsOutcome {
        pub sent: bool,
        pub reason: String,
        /// Only a positive delay asks the phone to set an alarm.
        pub retry_after: i64,
        pub smaller: bool,
    }
    pub struct MmsFetch {
        pub address: String,
        pub host: String,
        pub ask_with_id: bool,
        pub gone: bool,
    }
    pub struct MmsWaiting {
        pub location: String,
        pub transaction: String,
        pub subscription: i32,
        pub since: i64,
        pub tries: i32,
        pub asked: i64,
    }
    pub struct MmsQueue {
        pub keep: Vec<String>,
        pub due: Vec<MmsWaiting>,
    }
}

calls! {
    now {
        /// A send result, including the carrier's own answer where Android reports success.
        pub fn mms_outcome(code: i32, http: i32, status: Option<u8>, said: &str, tries: i32) -> MmsOutcome {
            let refusal = if code == -1 { mms_refusal(status, said) } else { None };
            let sent = code == -1 && refusal.is_none();
            let temporary = matches!(code, 3 | 6 | 8) || code == 4 && (http == 0 || http >= 500);
            let retry_after = if temporary && (1..3).contains(&tries) { if tries == 1 { 20 * SECOND } else { 90 * SECOND } } else { 0 };
            let smaller = refusal.is_some() || code == 13 || (code == 4 && http >= 400);
            let reason = if sent { String::new() } else { refusal.unwrap_or_else(|| mms_reason(code, http, false)) };
            MmsOutcome { sent, reason, retry_after, smaller }
        }
        /// A retry alarm can act only on a message still in the outbox.
        pub fn mms_next_try(in_outbox: bool, tries: i32) -> Option<i32> {
            (in_outbox && (1..3).contains(&tries)).then(|| tries + 1)
        }
        /// What goes beside a failed message and in the phone's record of the last send or fetch.
        pub fn mms_reason(code: i32, http: i32, download: bool) -> String {
            match code {
                -1 if download => "the carrier sent nothing",
                2 => "this phone has no picture-message settings (APN) for its SIM",
                3 => "the carrier's picture-message service couldn't be reached. Check mobile data",
                4 if download && matches!(http, 404 | 410) => "the carrier no longer has it (it kept it for a few days)",
                4 if download && http > 0 => return format!("the carrier's server refused (HTTP {http})"),
                4 if http > 0 => return format!("the carrier's server refused it (HTTP {http})"),
                4 => "the carrier's server couldn't be reached. Check mobile data",
                5 if download => "Android couldn't write the message for this app",
                5 => "Android couldn't read the message from this app",
                6 => "the carrier asked for it to be tried again later",
                7 => "this phone's picture-message settings are incomplete",
                8 => "there is no mobile data connection. Picture messages need mobile data, even on Wi-Fi",
                9 | 10 => "the SIM it would go from isn't active",
                11 => "mobile data is off. Picture messages need it, even on Wi-Fi",
                12 => "the carrier has picture messaging switched off for this SIM",
                13 if download => "it is too large",
                13 => "it is too large for the carrier",
                _ => return format!("Android gave no reason (code {code})"),
            }
            .into()
        }
        /// The message service's reply, where it did not accept a message.
        pub fn mms_refusal(status: Option<u8>, said: &str) -> Option<String> {
            let status = status?;
            let what = match status {
                0x80 => return None,
                0x82 | 0xe1 => "the carrier denied the service (this line may not have picture messaging)",
                0x83 | 0xe2 => "the carrier couldn't read the message",
                0x84 | 0xc1 | 0xe3 => "the carrier doesn't know the number it is for",
                0x86 | 0xc3 => "the carrier had a network problem",
                0x87 | 0xe5 => "the carrier won't carry what is in it",
                0x88 => "the carrier doesn't support this kind of message",
                0xeb => "the line has no credit for it",
                0xc0..=0xdf => "the carrier couldn't take it just now",
                _ => "the carrier refused it",
            };
            let said = said.trim();
            Some(if said.is_empty() { format!("{what} (status 0x{status:02X})") } else { format!("{what}: \"{said}\"") })
        }
        /// Some carriers want the transaction id after a final equals sign. A 404 gets one more try with it.
        pub fn mms_fetch(location: &str, transaction: &str, append: bool, http: i32) -> MmsFetch {
            let id = transaction.trim();
            let can = location.ends_with('=') && !id.is_empty();
            let address = if can && append { format!("{location}{id}") } else { location.into() };
            let ask_with_id = http == 404 && can && !append;
            let host = location
                .trim()
                .split_once("://")
                .filter(|(protocol, _)| !protocol.is_empty() && protocol.bytes().all(|b| b.is_ascii_alphabetic()))
                .and_then(|(_, tail)| tail.split(['/', ':', '?', '#']).next())
                .filter(|name| !name.is_empty() && !name.contains('@'))
                .unwrap_or("an address with no server in it")
                .into();
            MmsFetch { address, host, ask_with_id, gone: !ask_with_id && matches!(http, 404 | 410) }
        }
        /// Updates the phone's waiting set. A location without a subscription is removed.
        pub fn mms_waiting(lines: Vec<&str>, location: Option<&str>, transaction: &str, subscription: Option<i32>, now: i64) -> MmsQueue {
            let mut all: Vec<_> = lines.into_iter().filter_map(MmsWaiting::read).collect();
            all.sort_by_key(|one| one.since);
            if let Some(location) = location {
                let had = all.iter().find(|it| it.location == location).cloned();
                all.retain(|it| it.location != location);
                if let Some(subscription) = subscription.filter(|_| !location.contains(SEP) && !transaction.contains(SEP)) {
                    let since = had.as_ref().map_or(now, |it| it.since);
                    let tries = had.as_ref().map_or(1, |it| it.tries.saturating_add(1));
                    let transaction = if transaction.is_empty() { had.map(|it| it.transaction).unwrap_or_default() } else { transaction.into() };
                    all.push(MmsWaiting { location: location.into(), transaction, subscription, since, tries, asked: now });
                }
            } else {
                all.retain(|it| now.saturating_sub(it.since) < 5 * DAY && it.tries < 8);
            }
            let keep = all.iter().map(MmsWaiting::line).collect();
            let due = all.into_iter().filter(|it| now.saturating_sub(it.asked) > 2 * MINUTE).collect();
            MmsQueue { keep, due }
        }
        /// How long to keep trying to read an already fetched message.
        pub fn mms_kept(modified: i64, now: i64) -> bool {
            now.saturating_sub(modified) <= 14 * DAY
        }
        /// Keep space for the envelope. A ready-made sticker has the carrier's full allowance.
        pub fn mms_limits(carrier: Option<i32>) -> MmsLimits {
            let carrier = carrier.unwrap_or(300 * 1024).max(100 * 1024);
            let maximum = carrier.min(1024 * 1024);
            MmsLimits { maximum, voice: maximum - 8 * 1024, sticker: carrier - 8 * 1024 }
        }
        /// What each photo can take, after the words, ready parts and wrapping.
        pub fn mms_budget(maximum: i32, words: i32, ready: i32, photos: i32, smaller: bool) -> i32 {
            let count = photos.max(1);
            if smaller {
                return 280 * 1024 / count;
            }
            let room = mms_limits(Some(maximum)).voice.saturating_sub(words.max(0)).saturating_sub(ready.max(0));
            (room / count).max(40 * 1024)
        }
        /// The sender and the other recipients, once each. Android has already compared each number with the SIMs.
        pub fn mms_people(sender: &str, recipients: i32, others: Vec<&str>) -> Vec<String> {
            let mut seen = HashSet::new();
            let mut people = vec![];
            for one in std::iter::once(sender).chain(others.into_iter().take(if recipients > 1 { usize::MAX } else { 0 })) {
                if one.trim().is_empty() {
                    continue;
                }
                let digits: String = one.chars().rev().filter(|c| super::phone::digit(*c).is_some()).take(10).collect();
                if seen.insert(if digits.is_empty() { one.to_string() } else { digits.chars().rev().collect() }) {
                    people.push(one.to_string());
                }
            }
            if people.is_empty() {
                people.push(sender.into());
            }
            people
        }
    }
}

const SEP: char = '\x01';

impl MmsWaiting {
    fn read(line: &str) -> Option<Self> {
        let mut fields = line.split(SEP);
        Some(Self {
            location: fields.next()?.into(),
            transaction: fields.next()?.into(),
            subscription: fields.next()?.parse().unwrap_or(-1),
            since: fields.next()?.parse().unwrap_or_default(),
            tries: fields.next()?.parse().unwrap_or_default(),
            asked: fields.next()?.parse().unwrap_or_default(),
        })
    }
    fn line(&self) -> String {
        format!("{}{SEP}{}{SEP}{}{SEP}{}{SEP}{}{SEP}{}", self.location, self.transaction, self.subscription, self.since, self.tries, self.asked)
    }
}
