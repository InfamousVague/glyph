//! Where a request from outside leads. A share is still a draft, even when it contains a link.
use crate::circles::{circle_word_in, circle_word_tidy, links, record::Circle};
use crate::open_chat::later::chat_of;
use crate::relays::here::{RelayInUse, relay_host_is_here};
use crate::relays::{address, choice};
use crate::signed::add_link_read;
use crate::text::units;
use crate::{calls, names, wire};
use std::borrow::Cow;

names! {
    pub enum OpenFrom { Phone, Desktop, Join, Clipboard, Notice }
    /// An invite, relay, pairing or add request is an offer. Opening it never grants it.
    pub enum OpenPlace { Ignore, Incomplete, CircleInvite, Blend, Word, Add, Relay, Pair, Circle, Space, Thread, Devices, Inbox, Widget, Computers, Addresses, Compose }
    pub enum OpenWhen { Ignore, HoldCircle, HoldAdd, Now }
}

wire! {
    pub struct Destination {
        pub place: OpenPlace,
        /// The link, word, seed, room, thread number or chat id.
        pub target: String,
        pub network: Option<String>,
        pub message: Option<String>,
        pub root: Option<String>,
        /// The value to keep over a restart before the first sign-in.
        pub pending: Option<String>,
    }
    pub struct OpenIntent<'a> {
        pub widget: Option<&'a str>,
        pub inbox: Option<&'a str>,
        pub circle: Option<&'a str>,
        pub add: Option<&'a str>,
        pub relay: Option<&'a str>,
        pub pair: Option<&'a str>,
        pub computers: bool,
        pub thread: Option<i64>,
        pub addressed: bool,
        pub body: bool,
    }
    pub struct OpenGate {
        pub shell: bool,
        pub navigator: bool,
        pub ready: bool,
        pub due: bool,
        pub standalone: bool,
        pub named: bool,
    }
    pub struct OpenPlan {
        pub when: OpenWhen,
        pub to: Destination,
        pub notification: bool,
        pub kind: String,
    }
    pub struct PendingFriend {
        pub saved: Option<String>,
        pub check: bool,
        pub fresh: bool,
    }
    pub struct InstallInvite {
        pub saved: Option<String>,
        pub mark: bool,
        pub read: bool,
    }
}

impl Destination {
    fn new(place: OpenPlace, target: &str) -> Self {
        Self { place, target: target.into(), network: None, message: None, root: None, pending: None }
    }
    fn held(mut self, link: Option<&str>) -> Self {
        self.pending = link.map(Into::into);
        self
    }
}

calls! {
    now {
        /// What the phone opens, in priority order. A share is never parsed as an invitation.
        pub fn open_request(request: OpenIntent, gate: OpenGate) -> OpenPlan {
            use OpenPlace::*;
            let notification = request.inbox.is_some() || request.thread.is_some() || request.computers;
            let kind = if request.inbox==Some("account:devices") { "device" }
                else if request.circle.is_some() { "circle_link" }
                else if request.add.is_some() { "add_link" }
                else if request.relay.is_some() { "relay_link" }
                else if request.pair.is_some() { "pairing" }
                else if request.computers { "computers" }
                else if let Some(key) = request.inbox {
                    match key.split(':').next() {
                        Some("circle")=>"circle", Some("space")=>"space", Some("snooze")=>"snooze", _=>"network_chat",
                    }
                } else if request.thread.is_some() { "thread" }
                else if request.body { "share" } else { "conversation" };
            let when = if request.add.is_some() && !gate.shell { OpenWhen::HoldAdd }
                else if request.circle.is_some() && (!gate.ready || (!gate.named && (gate.due || gate.standalone))) { OpenWhen::HoldCircle }
                else if !gate.navigator || !gate.ready {OpenWhen::Ignore} else {OpenWhen::Now};
            let to = if let Some(target) = request.widget {Destination::new(Widget,target)}
                else if let Some(key) = request.inbox {notice(key)}
                else if let Some(link) = request.circle {open_text(link,OpenFrom::Phone)}
                else if let Some(link) = request.add {Destination::new(Add,link)}
                else if let Some(link) = request.relay {Destination::new(Relay,link)}
                else if let Some(link) = request.pair {Destination::new(Pair,link)}
                else if request.computers {Destination::new(Computers,"")}
                else if let Some(thread) = request.thread {Destination::new(Thread,&thread.to_string())}
                else if request.addressed {Destination::new(Addresses,"")}
                else {Destination::new(Compose,"")};
            OpenPlan {when,to,notification,kind:kind.into()}
        }

        /// An install invite from the browser's fragment. A plus in it is literal.
        pub fn page_invite(fragment: &str) -> Option<String> {
            // Uri.decodeComponent requires ASCII source bytes; non-ASCII text comes from escapes.
            if fragment.len() > 1536 || !fragment.is_ascii() { return None; }
            let mut parts=fragment.strip_prefix("invite=")?.split('%');
            let mut bytes=parts.next()?.as_bytes().to_vec();
            for part in parts {
                let hex = part.get(..2)?;
                if !hex.as_bytes().iter().all(u8::is_ascii_hexdigit) { return None; }
                bytes.push(u8::from_str_radix(hex, 16).ok()?);
                bytes.extend_from_slice(&part.as_bytes()[2..]);
            }
            if bytes.starts_with(b"\xef\xbb\xbf") { bytes.drain(..3); }
            String::from_utf8(bytes).ok()
        }

        /// A system link, a paste in Join, or the key on a notification.
        pub fn open_text(text: &str, from: OpenFrom) -> Destination {
            if from == OpenFrom::Notice { return notice(text); }
            let link = normalise(text);
            let raw = units::trim(text);
            let lower = raw.to_ascii_lowercase();
            let ignore = || Destination::new(OpenPlace::Ignore, "");
            if lower.starts_with("ghostmsg://pair/") || lower == "ghostmsg://pair" {
                return if from == OpenFrom::Phone { Destination::new(OpenPlace::Pair, raw) } else { ignore() };
            }
            if lower.starts_with("ghostmsg://relay") {
                if !matches!(from, OpenFrom::Phone | OpenFrom::Desktop) { return ignore(); }
                return Destination::new(if address::relay_from_link(raw).is_some() { OpenPlace::Relay } else { OpenPlace::Incomplete }, raw);
            }
            if let Some(add) = add_link_read(text) {
                let keep = add.referral.is_some();
                if from == OpenFrom::Join || (from == OpenFrom::Clipboard && !(keep && raw.starts_with("https://"))) {
                    return ignore();
                }
                return Destination::new(OpenPlace::Add, raw).held(keep.then_some(raw));
            }
            if lower.starts_with("ghostmsg:") && !lower.starts_with("ghostmsg://join") { return ignore(); }
            if let Some(invite) = links::link_in(&link) {
                let place = if Circle::link_in(invite).is_some() { OpenPlace::CircleInvite } else { OpenPlace::Blend };
                return Destination::new(place, invite).held(Some(invite));
            }
            if from == OpenFrom::Clipboard { return ignore(); }
            if from == OpenFrom::Join && links::Invite::from_link(&link).is_some() {
                return Destination::new(OpenPlace::Blend, &link);
            }
            if let Some(word) = circle_word_in(&link).or_else(|| {
                if from == OpenFrom::Join && !link.contains('/') { circle_word_tidy(&link) } else { None }
            }) {
                return Destination::new(OpenPlace::Word, &word).held(Some(&link));
            }
            Destination::new(OpenPlace::Incomplete, &link)
        }
        /// The page's Open button sends the same fragment by the app's scheme.
        pub fn join_address(text: &str) -> String { normalise(text).into_owned() }

        /// The clipboard is marked even when a direct link has already won.
        pub fn pending_friend_key() -> String { "pending_friend_invite".into() }
        pub fn pending_friend(saved: &str, fresh: bool, web: bool, held: bool) -> PendingFriend {
            let plan = install_invite(saved, false, fresh, held, false);
            // Even with a saved link, mark the install as checked without reading the clipboard.
            PendingFriend { saved: plan.saved, check: fresh && !web, fresh: plan.read }
        }
        pub fn pending_friend_clear(held: Option<&str>) -> bool {
            held.and_then(add_link_read).is_some_and(|add| add.referral.is_some())
        }
        pub fn install_invite(saved: &str, checked: bool, fresh: bool, held_add: bool, held_circle: bool) -> InstallInvite {
            let saved = (!held_add && add_link_read(saved).is_some_and(|add| add.referral.is_some())).then(|| saved.into());
            let read = !checked && fresh && !held_circle && !held_add && saved.is_none();
            InstallInvite { saved, mark: !checked, read }
        }

        /// The invite code is local to its directory.
        pub fn local_referral(link: &str, hub: &str, here: Option<RelayInUse>) -> Option<String> {
            let add = add_link_read(link)?;
            if add.relay == choice::for_links(hub) || add.relay.as_deref().is_some_and(|it| here.is_some_and(|relay|relay_host_is_here(relay,it))) {
                add.referral
            } else {
                None
            }
        }
    }
}

fn normalise(text: &str) -> Cow<'_, str> {
    let text = units::trim(text);
    const JOIN: &str = "ghostmsg://join";
    if text.get(..JOIN.len()).is_some_and(|it| it.eq_ignore_ascii_case(JOIN)) {
        let tail = &text[JOIN.len()..];
        format!("{}/join/{}", links::SITE, tail.strip_prefix('/').unwrap_or(tail)).into()
    } else {
        text.into()
    }
}

fn alert_place(key: &str) -> (&str, Option<&str>, Option<&str>) {
    let Some((chat, rest)) = key.rsplit_once('\u{1e}') else { return (key, None, None) };
    let mut parts = rest.split('\u{1f}');
    (chat, parts.next(), parts.next_back())
}

fn notice(key: &str) -> Destination {
    use OpenPlace::*;
    if key == "account:devices" {
        return Destination::new(Devices, "");
    }
    let Some((kind, id)) = key.split_once(':') else { return Destination::new(Ignore, "") };
    match kind {
        "circle" => Destination::new(Circle, id),
        "space" => Destination::new(Space, id),
        "snooze" => {
            let chat = chat_of(id);
            let mut it = match chat.split_once(':') {
                Some(("text", thread)) if thread.parse::<i64>().is_ok() => Destination::new(Thread, thread),
                Some(("space", room)) => Destination::new(Space, room),
                _ => return Destination::new(Ignore, ""),
            };
            it.message = id[chat.len()..].strip_prefix('#').map(Into::into);
            it
        }
        _ => {
            let (chat, message, root) = alert_place(id);
            let mut it = Destination::new(Inbox, chat);
            it.network = Some(kind.into());
            it.message = message.map(Into::into);
            it.root = root.map(Into::into);
            it
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_share_stays_a_draft_and_set_up_waits() {
        let gate = OpenGate { shell: false, navigator: false, ready: false, due: true, standalone: true, named: false };
        let mut request = OpenIntent {
            widget: None,
            inbox: None,
            circle: None,
            add: None,
            relay: None,
            pair: None,
            computers: false,
            thread: None,
            addressed: false,
            body: true,
        };
        assert_eq!(open_request(request.clone(), gate.clone()).to.place, OpenPlace::Compose);
        request.circle = Some("https://satellite.im/c/bookclub");
        let plan = open_request(request.clone(), gate.clone());
        assert_eq!(plan.when, OpenWhen::HoldCircle);
        assert_eq!(plan.to.place, OpenPlace::Word);
        request.circle = None;
        request.add = Some("ghostmsg://add/july");
        assert_eq!(open_request(request, gate).when, OpenWhen::HoldAdd);
        assert_eq!(page_invite("invite=a+b%23c").as_deref(), Some("a+b#c"));
        assert_eq!(page_invite("invite=xx%ff"), None);
    }

    #[test]
    fn browser_invite_decoding() {
        let cases: serde_json::Value = serde_json::from_str(include_str!("../vectors/web_decode_v9.json")).unwrap();
        for r in cases["invite"].as_array().unwrap() {
            assert_eq!(page_invite(r[0].as_str().unwrap()).as_deref(), r[1].as_str());
        }
    }

    #[test]
    fn addresses_and_message_targets() {
        let cases: serde_json::Value = serde_json::from_str(include_str!("../vectors/start_v1.json")).unwrap();
        for row in cases["links"].as_array().unwrap() {
            assert_eq!(join_address(row[0].as_str().unwrap()), row[1]);
        }
        for row in cases["notices"].as_array().unwrap() {
            let to = open_text(&format!("work:{}", row[0].as_str().unwrap()), OpenFrom::Notice);
            assert_eq!(to.target, row[1]);
            assert_eq!(to.message.as_deref(), row[2].as_str());
            assert_eq!(to.root.as_deref(), row[3].as_str());
        }
        let to = notice("snooze:text:42#message");
        assert_eq!((to.place, to.target.as_str(), to.message.as_deref()), (OpenPlace::Thread, "42", Some("message")));
        assert_eq!(notice("account:devices").place, OpenPlace::Devices);
        assert_eq!(notice("snooze:space:a:b#c").target, "a:b");
        assert_eq!(notice("snooze:text:abc").place, OpenPlace::Ignore);
    }

    #[test]
    fn one_install_and_an_explicit_link() {
        use OpenFrom::*;
        use OpenPlace::*;
        let link = "https://satellite.im/add/july?ref=K7PQ2MXR";
        assert_eq!(open_text(link, Clipboard).pending.as_deref(), Some(link));
        assert!(!install_invite(link, false, true, false, false).read);
        assert!(install_invite("", false, true, false, false).read);
        assert!(!install_invite("", true, true, false, false).read);
        assert!(!install_invite("", false, true, false, true).read);
        assert_eq!(open_text("ghostmsg://add/july", Desktop).pending, None);
        assert_eq!(open_text("ghostmsg://pair/abc", Desktop).place, Ignore);
        assert_eq!(open_text("ghostmsg://pair/abc", Phone).place, Pair);
        assert_eq!(open_text("A Book Club", Join).target, "a-book-club");
        assert_eq!(open_text("https://gogho.st/c/bookclub", Phone).place, Word);
        let to = open_text(&format!("ghostmsg://join/#c.{}", "ab".repeat(32)), Desktop);
        assert_eq!(to.place, CircleInvite);
        assert_eq!(to.pending, Some(to.target));
    }
}
