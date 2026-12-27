//! Where a relay is: at a server's address, its hub (`wss://relay.example.com/hub`), or in someone's app, behind another
//! relay (`ghost-relay://NAME?n=...&via=...`); and the link that hands an address over. They are read strictly: an address
//! that two readers could take for two places is no address.
use crate::files::{is_hex, unhex};
use crate::text::{is_gap, units};
use crate::{calls, wire};
use std::collections::HashMap;
use std::fmt::Write;
use std::net::{Ipv4Addr, Ipv6Addr};

wire! {
    /// The address of a relay in someone's app: its name, the device it runs on, and the hub it waits at.
    pub struct Hosted {
        pub relay: String,
        pub node: Option<String>,
        pub via: Option<String>,
    }
}

calls! {
    now {
        /// What the person typed, or a link that was shared, as a relay's address; empty for nothing, none for what is no
        /// address.
        pub fn relay_tidy(typed: &str) -> Option<String> {
            tidy(typed)
        }
        /// A hub's address in the one way it is kept and compared.
        pub fn relay_canonical(address: &str) -> Option<String> {
            canonical(address)
        }
        /// Whether it can be the relay in `maya@relay.example.com`.
        pub fn relay_is_host(host: &str) -> bool {
            is_relay_host(host)
        }
        /// The relay in someone's app that this is the address of.
        pub fn relay_hosted(address: &str) -> Option<Hosted> {
            Hosted::read(address)
        }
        pub fn relay_written(relay: Hosted) -> String {
            relay.to_string()
        }
        pub fn relay_is_hosted(address: &str) -> bool {
            is_ghost_relay(address)
        }
        /// The hub of a relay on the network one is on.
        pub fn relay_local_hub(address: &str, port: u16) -> String {
            local_hub(address, port)
        }
        /// The link that hands over a relay's address, and the address such a link hands over.
        pub fn relay_link_to(address: &str) -> String {
            relay_link(address)
        }
        pub fn relay_in_link(link: &str) -> Option<String> {
            relay_from_link(link)
        }
    }
}

/// The longest a hub's address may be, and one of a relay in an app, which has a hub's in it.
pub const ADDRESS_MOST: usize = 200;
pub const HOSTED_MOST: usize = 400;
const HOST_MOST: usize = 120;

/// The last part of the names that lead nowhere but the network one is on.
const LOCAL: [&str; 10] = ["localhost", "local", "internal", "intranet", "lan", "home", "corp", "localdomain", "arpa", "private"];

/// A server's address in its parts. The scheme and the host are in small letters, and an IPv6 host has its brackets.
struct Parts<'a> {
    scheme: String,
    host: String,
    port: Option<u16>,
    path: &'a str,
}

impl<'a> Parts<'a> {
    fn read(address: &'a str) -> Option<Self> {
        let (scheme, rest) = address.split_once("://")?;
        let (place, path) = rest.split_at(rest.find('/').unwrap_or(rest.len()));
        let (host, port) = read_place(place).filter(|_| is_path(path))?;
        Some(Self { scheme: scheme.to_ascii_lowercase(), host, port, path })
    }

    /// Those of a hub, each as it has to be.
    fn of_hub(address: &'a str) -> Option<Self> {
        let it = Self::read(address).filter(|_| address.len() <= ADDRESS_MOST)?;
        let fits = matches!(&*it.scheme, "wss" | "ws") && !it.host.split('.').any(str::is_empty) && !it.path.contains('%');
        fits.then_some(it)
    }

    /// The host, and the port where it is not the usual one.
    fn place(&self) -> String {
        let usual = if self.scheme == "wss" { 443 } else { 80 };
        self.port.filter(|port| *port != usual).map_or_else(|| self.host.clone(), |port| format!("{}:{port}", self.host))
    }

    fn is_local(&self) -> bool {
        if let Some(v6) = self.host.strip_prefix('[').and_then(|host| host.strip_suffix(']')) {
            return v6 == "::1" || v6.parse::<Ipv6Addr>().is_ok_and(|it| it.is_unique_local());
        }
        match self.host.parse::<Ipv4Addr>() {
            Ok(v4) => v4.is_private() || v4.is_loopback(),
            Err(_) => self.host.ends_with(".local"),
        }
    }
}

/// Whether every letter has its place in a path, and no part of it leads back.
fn is_path(path: &str) -> bool {
    path.bytes().all(|c| c.is_ascii_alphanumeric() || b"-._~!$&'()*+,;=:/%".contains(&c)) && !path.split('/').any(|part| part == "." || part == "..")
}

/// A host and the port after it, if there is one. A host whose last part is a number is an IPv4 address and must be a whole
/// one, or some would take it for another than others do.
pub(crate) fn read_place(place: &str) -> Option<(String, Option<u16>)> {
    let end = if place.starts_with('[') { place.find(']')? + 1 } else { place.find(':').unwrap_or(place.len()) };
    let (host, port) = (place[..end].to_ascii_lowercase(), &place[end..]);
    let port = match port.strip_prefix(':') {
        Some(digits) if !digits.starts_with(['0', '+']) => Some(digits.parse().ok()?),
        None if port.is_empty() => None,
        _ => return None,
    };
    let is_number = |last: &str| match last.strip_prefix("0x") {
        Some(rest) => rest.bytes().all(|c| c.is_ascii_hexdigit()),
        None => !last.is_empty() && last.bytes().all(|c| c.is_ascii_digit()),
    };
    let fits = match host.strip_prefix('[') {
        Some(rest) => rest.strip_suffix(']')?.parse::<Ipv6Addr>().is_ok(),
        None if host.rsplit('.').next().is_some_and(is_number) => host.parse::<Ipv4Addr>().is_ok(),
        None => !host.is_empty() && host.bytes().all(|c| c.is_ascii_alphanumeric() || b"-_.".contains(&c)),
    };
    fits.then_some((host, port))
}

/// A hub's address in the one way it is kept and compared. None for what is none.
pub fn canonical(address: &str) -> Option<String> {
    let it = Parts::of_hub(address)?;
    Some(format!("{}://{}{}", it.scheme, it.place(), it.path.trim_end_matches('/')))
}

/// The same for an address whose path ends in `/hub`, as a relay's does.
pub fn hub(address: &str) -> Option<String> {
    canonical(address).filter(|hub| hub.split_once("://").is_some_and(|(_, rest)| rest.ends_with("/hub")))
}

/// What the person typed, or a link that was shared, as a relay's address; empty for nothing, none for what is no address.
/// A server's stands for its hub, over TLS where nothing else is said.
pub fn tidy(typed: &str) -> Option<String> {
    let typed = units::trim(typed);
    if typed.is_empty() {
        return Some(String::new());
    }
    let (scheme, rest) = typed.split_once("://").unwrap_or(("wss", typed));
    // A port that is the web's own goes without saying; any other is kept as it was typed.
    let (scheme, implied) = match &*scheme.to_ascii_lowercase() {
        "ghostmsg" => return relay_from_link(typed),
        "ghost-relay" => return Hosted::read(typed).map(|it| it.to_string()),
        "wss" => ("wss", None),
        "https" => ("wss", Some(443)),
        "ws" => ("ws", None),
        "http" => ("ws", Some(80)),
        _ => return None,
    };
    let rest = rest.split(['?', '#']).next()?;
    let (place, path) = rest.split_at(rest.find('/').unwrap_or(rest.len()));
    // A colon with nothing after it, or 0, names no port.
    let bare = place.strip_suffix(":0").or(place.strip_suffix(':')).unwrap_or(place);
    let (host, port) = read_place(bare).filter(|(_, port)| port.is_none() || bare == place)?;
    let port = port.filter(|port| Some(*port) != implied).map(|port| format!(":{port}")).unwrap_or_default();
    let path = path.trim_end_matches('/');
    let address = format!("{scheme}://{host}{port}{path}{}", if path.ends_with("/hub") { "" } else { "/hub" });
    (!typed.contains(is_gap) && is_path(path) && address.len() <= ADDRESS_MOST).then_some(address)
}

/// What a sign-in at `address` is bound to.
pub fn host_of(address: &str) -> String {
    match Hosted::read(address) {
        Some(hosted) => hosted.signed().into(),
        None => Parts::read(address).map(|it| it.place()).unwrap_or_default(),
    }
}

/// The host alone of a server's address; empty for any other.
pub fn bare_host(address: &str) -> String {
    Parts::read(units::trim(address)).map(|it| it.host).unwrap_or_default()
}

/// The host written after a username's `@` for someone on the relay at `hub`. None where it can't be written so.
pub fn written(hub: &str) -> Option<String> {
    Parts::read(hub).filter(|it| it.scheme == "wss").map(|it| it.place()).filter(|host| is_relay_host(host))
}

/// The host an account is shown at, of one of its homes, with its port where that is not the usual one.
pub fn host_of_home(address: &str) -> Option<String> {
    let address = if let Some(hosted) = Hosted::read(address) { hosted.via? } else { address.into() };
    Some(Parts::of_hub(&address)?.place().replace(['[', ']'], ""))
}

/// Whether it can be the relay in `maya@relay.example.com`: a name of two parts or more in small letters, with a port if
/// it needs one.
pub fn is_relay_host(host: &str) -> bool {
    let label = |label: &str| (1..=63).contains(&label.len()) && !label.starts_with('-') && !label.ends_with('-');
    let small = host.bytes().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || b".-:".contains(&c));
    host.len() <= HOST_MOST && small && read_place(host).is_some_and(|(name, _)| name.contains('.') && name.split('.').all(label))
}

pub fn hub_of_host(host: &str) -> Option<String> {
    canonical(&format!("wss://{host}/hub")).filter(|_| is_relay_host(host))
}

/// Whether a relay someone else named may be asked: one on the public internet, at the usual port.
pub fn may_ask(host: &str) -> bool {
    let Some((name, port)) = read_place(host).filter(|_| is_relay_host(host)) else { return false };
    let public = match name.parse() {
        Ok(v4) => is_public(v4),
        Err(_) => !LOCAL.iter().any(|last| name.ends_with(&format!(".{last}"))),
    };
    port.is_none_or(|port| port == 443) && public
}

/// Whether an IPv4 address is one on the public internet.
pub fn is_public(it: Ipv4Addr) -> bool {
    !matches!(
        it.octets(),
        [0 | 10 | 127 | 224..=255, ..]
            | [100, 64..=127, ..]
            | [169, 254, ..]
            | [172, 16..=31, ..]
            | [192, 168, ..]
            | [192, 0, 0 | 2, _]
            | [192, 88, 99, _]
            | [198, 18 | 19, ..]
            | [198, 51, 100, _]
            | [203, 0, 113, _]
    )
}

impl Hosted {
    pub fn read(text: &str) -> Option<Self> {
        let text = units::trim(text);
        let (relay, mut asked) = read_asked(text, "ghost-relay").filter(|(relay, _)| text.len() <= HOSTED_MOST && is_hex(relay, 32))?;
        let node = asked.remove("n").map(|node| node.to_ascii_lowercase());
        let via = asked.remove("via").map(|via| hub(&via));
        let fits = node.as_ref().is_none_or(|node| is_hex(node, 64)) && via != Some(None);
        fits.then(|| Self { relay, node, via: via.flatten() })
    }

    /// What a sign-in there is bound to: the device it was reached on, whose key the way there proves, or its own name
    /// where it runs in this app.
    pub fn signed(&self) -> &str {
        self.node.as_ref().unwrap_or(&self.relay)
    }
}

/// The address, as it is read back.
impl std::fmt::Display for Hosted {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let node = self.node.as_ref().map(|node| format!("n={node}"));
        let via = self.via.as_ref().map(|via| format!("via={}", escaped(via)));
        write!(f, "ghost-relay://{}", self.relay)?;
        node.into_iter().chain(via).enumerate().try_for_each(|(i, one)| write!(f, "{}{one}", if i == 0 { '?' } else { '&' }))
    }
}

pub fn is_ghost_relay(text: &str) -> bool {
    units::trim(text).split_once("://").is_some_and(|(scheme, _)| scheme.eq_ignore_ascii_case("ghost-relay"))
}

/// The hub of a relay on the network one is on.
pub fn local_hub(address: &str, port: u16) -> String {
    if address.contains(':') { format!("ws://[{address}]:{port}/hub") } else { format!("ws://{address}:{port}/hub") }
}

/// Whether a hub is on the network one is on, the only kind that is asked without TLS.
pub fn is_local_hub(address: &str) -> bool {
    Parts::of_hub(address).is_some_and(|hub| hub.scheme == "ws" && hub.is_local())
}

/// The link that hands over a relay's address.
pub fn relay_link(address: &str) -> String {
    format!("ghostmsg://relay?a={}", escaped(address))
}

/// The address such a link hands over: of a relay behind another, or of a hub on the network one is on.
pub fn relay_from_link(text: &str) -> Option<String> {
    let (_, asked) = read_asked(units::trim(text), "ghostmsg").filter(|(what, _)| what == "relay")?;
    let address = asked.get("a")?;
    let hosted = Hosted::read(address).map(|hosted| hosted.to_string());
    hosted.or_else(|| hub(address).filter(|hub| is_local_hub(hub)))
}

/// Of `scheme://NAME?...`, the name in small letters and what is asked after it.
fn read_asked(text: &str, scheme: &str) -> Option<(String, HashMap<String, String>)> {
    let (_, rest) = text.split_once("://").filter(|(its, _)| its.eq_ignore_ascii_case(scheme))?;
    let (name, query) = rest.split_once('?').unwrap_or((rest, ""));
    Some((name.strip_suffix('/').unwrap_or(name).to_ascii_lowercase(), read_query(query)?))
}

/// What is asked after an address's `?`, by its names. None where a letter has no place in an address, an escape is no
/// text, or a name is there twice.
pub fn read_query(query: &str) -> Option<HashMap<String, String>> {
    let mut all = HashMap::new();
    for part in query.split('&').filter(|part| !part.is_empty()) {
        let (name, said) = part.split_once('=').unwrap_or((part, ""));
        if all.insert(unescaped(name)?, unescaped(said)?).is_some() {
            return None;
        }
    }
    Some(all)
}

fn unescaped(text: &str) -> Option<String> {
    if !text.bytes().all(|c| c.is_ascii_alphanumeric() || b"-._~!$'()*+,;=:@/?%[]".contains(&c)) {
        return None;
    }
    let spaced = text.replace('+', " ");
    let mut parts = spaced.split('%');
    let mut bytes = parts.next()?.as_bytes().to_vec();
    for part in parts {
        bytes.extend(unhex(part.get(..2)?)?);
        bytes.extend(&part.as_bytes()[2..]);
    }
    String::from_utf8(bytes).ok()
}

/// A URI component, as used in pairing links and per-device settings.
pub(crate) fn component(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() || b"-_.!~*'()".contains(&byte) {
            out.push(char::from(byte));
        } else {
            write!(out, "%{byte:02X}").expect("room");
        }
    }
    out
}

/// The fields of a form in the order supplied, with a plus for each space.
pub(crate) fn form(fields: &[(&str, &str)]) -> String {
    fields.iter().map(|(name, value)| format!("{}={}", escaped(name), escaped(value))).collect::<Vec<_>>().join("&")
}

/// A text as a value after an address's `?`.
pub fn escaped(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.bytes() {
        match c {
            b' ' => out.push('+'),
            _ if c.is_ascii_alphanumeric() || b"-._~".contains(&c) => out.push(c as char),
            _ => write!(out, "%{c:02X}").expect("room"),
        }
    }
    out
}
