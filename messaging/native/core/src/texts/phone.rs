//! Contacts, groups, outgoing texts and packets that arrive while the app is away.
use crate::json::Json;
use crate::text::{base64, letters};
use crate::time::DAY;
use crate::{calls, json, names, wire};
use std::collections::HashSet;

const GROUP: &str = "@group.ghost-sms.com";
const MEMBER: &str = "@member.ghost-sms.com";

wire! {
    pub struct SmsContact {
        pub main: String,
        pub lookup: Option<String>,
    }
    pub struct SmsPacket {
        pub address: String,
        pub bytes: Vec<u8>,
        pub at: i64,
    }
    pub struct SmsDestination {
        pub people: Vec<String>,
        pub way: SmsWay,
    }
    pub struct SmsPrevious {
        pub package: Option<String>,
        pub label: Option<String>,
        pub remember: bool,
        pub sideloaded: bool,
        pub since: i64,
    }
}
names! {
    pub enum SmsWay { Empty, Group, Username, Beside, Text, Picture }
}

calls! {
    now {
        /// A number as the phone's records name it. The bridge's placeholders are kept whole.
        pub fn sms_number(address: &str) -> String {
            let address = address.trim();
            if placeholder(address) {
                return address.into();
            }
            let mut digits: Vec<_> = address.chars().rev().filter(|&c| digit(c).is_some()).take(10).collect();
            if digits.len() < 7 {
                return address.to_lowercase();
            }
            digits.reverse();
            digits.into_iter().collect()
        }
        /// The number without an extension and where to look in the contacts. Android still compares candidates.
        pub fn sms_contact(number: &str) -> SmsContact {
            let main = number.split([',', ';', 'p', 'P', 'w', 'W', 'x', 'X']).next().unwrap_or_default();
            let lookup = if number.contains('@') || main.chars().any(letters::is_letter) {
                None
            } else {
                let mut digits: Vec<_> = main.chars().rev().filter_map(digit).take(7).collect();
                digits.reverse();
                (!digits.is_empty()).then(|| digits.into_iter().collect())
            };
            SmsContact { main: main.into(), lookup }
        }
        /// Resolves the recipients once, before the phone asks for a thread or writes an outbox row.
        pub fn sms_destination(addresses: Vec<&str>, group: bool, default_app: bool, attachments: bool) -> SmsDestination {
            let mut seen = HashSet::new();
            let people: Vec<_> = addresses.into_iter().map(str::trim).filter(|it| !it.is_empty() && seen.insert(*it)).map(String::from).collect();
            let way = if people.is_empty() {
                SmsWay::Empty
            } else if group || people.iter().any(|it| placeholder(it)) {
                SmsWay::Group
            } else if people.iter().any(|it| it.starts_with('@')) {
                SmsWay::Username
            } else if !default_app {
                SmsWay::Beside
            } else if people.len() == 1 && !attachments {
                SmsWay::Text
            } else {
                SmsWay::Picture
            };
            SmsDestination { people, way }
        }
        /// A group's provider address, or the stand-in of a member.
        pub fn sms_standin(id: &str, member: bool) -> String {
            let mut address: String = id.chars().map(|c| if c.is_ascii_digit() { (c as u8 - b'0' + b'g') as char } else { c }).collect();
            address.push_str(if member { MEMBER } else { GROUP });
            address
        }
        /// A group's id, or the name of a member without a contact.
        pub fn sms_standin_name(address: &str, member: bool) -> Option<String> {
            let name = address.strip_suffix(if member { MEMBER } else { GROUP })?;
            if name.len() != 32 || !name.bytes().all(|b| (b'a'..=b'p').contains(&b)) {
                return None;
            }
            let id: String = name.bytes().map(|b| if b >= b'g' { (b - b'g' + b'0') as char } else { b as char }).collect();
            Some(if member { format!("Someone · {}", &id[..4]) } else { id })
        }
        /// The address to show, or the address to use for a route when no member id is given.
        pub fn sms_listed(member: Option<&str>, written: &str, known: Option<&str>, held: Vec<&str>) -> String {
            if let Some(known) = known {
                return known.into();
            }
            if written.is_empty() || written.starts_with('@') || held.contains(&sms_number(written).as_str()) {
                return member.map(|id| sms_standin(id, true)).unwrap_or_default();
            }
            written.into()
        }
        /// The bounded queue for Android's data-text receiver, kept in arrival order.
        pub fn sms_hold(kept: &str, address: &str, bytes: &[u8], now: i64) -> String {
            let mut rows = sms_drain(kept, now);
            if !bytes.is_empty() && bytes.len() <= 133 {
                rows.push(SmsPacket { address: address.into(), bytes: bytes.to_vec(), at: now });
            }
            let first = rows.len().saturating_sub(60);
            Json::List(rows.into_iter().skip(first).map(|it| json!({"a":it.address,"b":base64::encode(&it.bytes),"t":it.at})).collect()).to_string()
        }
        /// Reads the last day's data texts. The phone removes the preference after this call.
        pub fn sms_drain(kept: &str, now: i64) -> Vec<SmsPacket> {
            let all = Json::read(kept).unwrap_or_default();
            let mut rows: Vec<_> = all
                .list()
                .unwrap_or_default()
                .iter()
                .rev()
                .filter_map(|it| {
                    let at = it.get("t")?.int()?;
                    if now.saturating_sub(at) > DAY {
                        return None;
                    }
                    let bytes = base64::decode(it.get_str("b")?)?;
                    if bytes.is_empty() || bytes.len() > 133 {
                        return None;
                    }
                    Some(SmsPacket { address: it.get_text("a")?, bytes, at })
                })
                .take(60)
                .collect();
            rows.reverse();
            rows
        }
        /// A whole wake envelope in a data text.
        pub fn sms_wake(bytes: &[u8]) -> bool {
            bytes.len() > 17
                && bytes[0] & 3 == 0
                && std::str::from_utf8(&bytes[17..]).ok().and_then(Json::read).is_some_and(|j| j.get_str("k") == Some("wake"))
        }
        /// Which texting app the person is leaving, and what the setup screen can say about it.
        pub fn sms_previous(current: Option<&str>, own: &str, kept: Option<&str>, installed: Vec<&str>, installer: Option<&str>, now: i64) -> SmsPrevious {
            let apps = [("com.google.android.apps.messaging", "Google Messages"), ("com.samsung.android.messaging", "Samsung Messages")];
            let other = current.filter(|it| *it != own);
            let package = other.or(kept).or_else(|| apps.iter().find(|(package, _)| installed.contains(package)).map(|it| it.0));
            let label = apps.iter().find(|(pkg, _)| Some(*pkg) == package).map(|it| it.1.into());
            let sideloaded = !matches!(installer, Some("com.android.vending" | "com.sec.android.app.samsungapps" | "com.amazon.venezia"));
            SmsPrevious { package: package.map(String::from), label, remember: other.is_some(), sideloaded, since: now.saturating_sub(30 * DAY) }
        }
        /// A web address that the phone can open from a message.
        pub fn sms_web_address(url: &str) -> bool {
            let Some((scheme, tail)) = url.trim().split_once("://") else { return false };
            if !scheme.eq_ignore_ascii_case("http") && !scheme.eq_ignore_ascii_case("https") {
                return false;
            }
            let host = tail.split(['/', '?', '#']).next().unwrap_or_default().rsplit('@').next().unwrap_or_default().split(':').next().unwrap_or_default();
            host.contains('.') && !host.chars().any(char::is_whitespace) && host.split('.').all(|it| !it.is_empty())
        }
        /// Whether to ask for the rest of a draft attachment to draw it.
        pub fn sms_picture(head: &[u8]) -> bool {
            [b"\xff\xd8".as_slice(), b"\x89PNG", b"GIF8", b"BM", b"\0\0\x01\0", b"II", b"MM"].iter().any(|prefix| head.starts_with(prefix))
                || head.get(8..12) == Some(b"WEBP")
                || head.get(4..8) == Some(b"ftyp")
        }
        /// Whether the first answer to a phone-link probe came from a relay.
        pub fn sms_relay_answer(status: i32, first: &str) -> bool {
            status == 200 && first.contains("Ghost Messaging relay")
        }
    }
}

fn placeholder(address: &str) -> bool {
    address.trim().to_lowercase().ends_with("@rcs.google.com")
}

// Decimal sets representable by one UTF-16 Char in the phone's address book.
pub(super) fn digit(c: char) -> Option<char> {
    if c.is_ascii() {
        return c.is_ascii_digit().then_some(c);
    }
    const ZERO: &[u32] = &[
        0x660, 0x6f0, 0x7c0, 0x966, 0x9e6, 0xa66, 0xae6, 0xb66, 0xbe6, 0xc66, 0xce6, 0xd66, 0xde6, 0xe50, 0xed0, 0xf20, 0x1040, 0x1090, 0x17e0,
        0x1810, 0x1946, 0x19d0, 0x1a80, 0x1a90, 0x1b50, 0x1bb0, 0x1c40, 0x1c50, 0xa620, 0xa8d0, 0xa900, 0xa9d0, 0xa9f0, 0xaa50, 0xabf0, 0xff10,
    ];
    let n = c as u32;
    let at = ZERO.partition_point(|&z| z <= n).checked_sub(1)?;
    char::from_digit(n - ZERO[at], 10)
}
