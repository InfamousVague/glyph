//! The links a circle's people hand on: to the circle itself, and a blend's invite to another circle. What counts in one
//! stands after its `#`, which no browser sends to a server, and after an `@` comes the relay it is on where that is not
//! one of Uplink's own.
use super::blend::Guest;
use super::record::{Circle, HUES, Record, SpaceKind, hue_of_seed, known_hue, words};
use crate::crypto::is_key;
use crate::files::{hex, is_hex, unhex};
use crate::json;
use crate::json::Json;
use crate::relays::address::is_relay_host;
use crate::text::{base64, is_gap, units};
use crate::time::DAY;

pub(crate) const SITE: &str = "https://uplinkmessenger.com";
/// The site under each name it has had, for links made then.
const SITES: [&str; 3] = [SITE, "https://satellite.im", "https://gogho.st"];

/// How long an invite to a blend is good that nobody took up: whoever has it could read what is said there.
pub const INVITE_LASTS: i64 = 7 * DAY;

impl Circle {
    /// `relay`: the host of the relay this app is on, where a link has to name it.
    pub fn link(&self, relay: Option<&str>) -> String {
        let owner = if self.owner.is_empty() { String::new() } else { format!(".{}", self.owner) };
        marked(format!("{SITE}/join/#c.{}.{}{owner}", self.seed, base64::for_link(self.record.name.as_bytes())), relay)
    }

    /// The circle a link, or what stands after its `#`, is of: only its name is known until its record has come.
    pub fn from_link(link: &str) -> Option<Self> {
        let mut parts = after_hash(link).strip_prefix("c.")?.split('.');
        let seed = parts.next().filter(|seed| is_hex(seed, 64))?;
        let (name, owner) = (parts.next().unwrap_or_default(), parts.next());
        (name.bytes().all(is_code) && owner.is_none_or(is_key) && parts.next().is_none()).then_some(())?;
        let owner = owner.unwrap_or_default();
        let name = base64::from_link(name).and_then(|name| String::from_utf8(name).ok()).unwrap_or_default();
        let name = Some(units::trim(&name)).filter(|name| !name.is_empty()).unwrap_or("Circle");
        Some(Self { seed: seed.into(), owner: owner.into(), record: Record::blank(owner, name, hue_of_seed(seed)), mine: false })
    }

    /// The first link to a circle among other words.
    pub fn link_in(text: &str) -> Option<&str> {
        let (at, start) = first_link(text, "c.", |rest| rest.get(..64).is_some_and(|seed| is_hex(seed, 64)))?;
        let mut end = start + 64;
        if text[end..].starts_with('.') {
            end += 1 + text[end + 1..].bytes().take_while(|c| is_code(*c)).count();
        }
        if text[end..].strip_prefix('.').and_then(|rest| rest.get(..66)).is_some_and(is_key) {
            end += 67;
        }
        if let Some(host) = text[end..].strip_prefix('@').and_then(host_at) {
            end += 1 + host.len();
        }
        Some(&text[at..end]).filter(|link| Self::from_link(link).is_some())
    }
}

/// An invite into a blend, for one circle: whoever manages the spaces of another takes it up.
#[derive(Clone, Debug, PartialEq)]
pub struct Invite {
    /// The space's.
    pub seed: String,
    /// The one circle's own, by which it is known in the blend.
    pub secret: String,
    /// The key of the host circle's owner, and how that circle is called and looks.
    pub owner: String,
    pub host_name: String,
    pub host_hue: String,
    pub name: String,
    pub kind: SpaceKind,
    /// When it was made, to the second; 0 where a link of long ago does not say.
    pub made: i64,
}

impl Invite {
    /// `[2][32: seed][32: secret][33: the owner's key][4: made, in seconds]`, then the words with a zero between them: the
    /// kind (none for a voice space), the host's colour, its name, and the space's.
    pub fn link(&self, relay: Option<&str>) -> String {
        let plain = |word: &str| units::trim(&word.replace('\0', " ")).to_owned();
        let kind = if self.kind == SpaceKind::Voice { "" } else { self.kind.word() };
        let words = [kind, &self.host_hue, &plain(&self.host_name), &plain(&self.name)].join("\0");
        let ids = [&self.seed, &self.secret, &self.owner].map(|id| unhex(id).unwrap_or_default()).concat();
        let made = ((self.made / 1000) as u32).to_be_bytes();
        marked(format!("{SITE}/join/#b.{}", base64::for_link(&[&[2], &ids[..], &made, words.as_bytes()].concat())), relay)
    }

    /// The invite in a text: its link, alone or among other words, or what stands after its `#`.
    pub fn from_link(text: &str) -> Option<Self> {
        let text = units::trim(text);
        let hash = after_hash(first_link(text, "b.", |_| true).and_then(|(at, _)| text[at..].split(is_gap).next()).unwrap_or(text));
        let code = hash.match_indices("b.").find_map(|(at, _)| {
            let rest = &hash[at + 2..];
            Some(&rest[..rest.bytes().take_while(|c| is_code(*c)).count()]).filter(|code| code.len() >= 40)
        });
        let bytes = base64::from_link(code?)?;
        let named = |word: Option<Json>, or: &str| words(word, 100).unwrap_or_else(|| or.into());
        if bytes.first() == Some(&b'{') {
            // As it was first written.
            let Json::Map(mut said) = Json::read(str::from_utf8(&bytes).ok()?)? else { return None };
            let hex = |key| said.get(key)?.str().filter(|it| is_hex(it, 64)).map(str::to_owned);
            let (seed, secret, owner) = (hex("s")?, hex("x")?, said.get("o")?.str().filter(|it| is_key(it))?.to_owned());
            let host_hue = known_hue(said.get("hh")).unwrap_or("indigo").into();
            let kind = said.get("k").and_then(Json::str).map_or(SpaceKind::Voice, SpaceKind::of);
            let (host_name, name) = (named(said.remove("hn"), "Circle"), named(said.remove("n"), "Blend"));
            return Some(Self { seed, secret, owner, host_name, host_hue, name, kind, made: 0 });
        }
        let ([2, ids @ ..], said) = bytes.split_at_checked(102)? else { return None };
        let owner = hex(&ids[64..97]);
        is_key(&owner).then_some(())?;
        let said = String::from_utf8_lossy(said);
        let mut said = said.split('\0');
        let kind = SpaceKind::of(said.next().unwrap_or_default());
        let host_hue = said.next().filter(|hue| HUES.contains(hue)).unwrap_or("indigo").into();
        let mut name = |or| named(said.next().map(Json::from), or);
        let (host_name, name) = (name("Circle"), name("Blend"));
        let made = i64::from(u32::from_be_bytes(ids[97..].try_into().ok()?)) * 1000;
        Some(Self { seed: hex(&ids[..32]), secret: hex(&ids[32..64]), owner, host_name, host_hue, name, kind, made })
    }

    /// The first link to a blend among other words, without what ends the sentence after it.
    pub fn link_in(text: &str) -> Option<&str> {
        let (at, _) = first_link(text, "b.", |_| true)?;
        let link = text[at..].split(is_gap).next()?.trim_end_matches(['.', ',', ';', ':', '!', '?', ')', '\'', '"']);
        Self::from_link(link).map(|_| link)
    }

    /// Nobody took it up in time: its host has taken it back, or is about to.
    pub fn lapsed(&self, now: i64) -> bool {
        super::blend::expired(self.made, now)
    }

    /// What the circle that takes it up keeps of it.
    pub fn guest(&self) -> Guest {
        let [secret, owner, name, hue] = [&self.secret, &self.owner, &self.host_name, &self.host_hue].map(Clone::clone);
        Guest { secret, owner, name, hue }
    }
}

/// An invite to a blend that came, and waits to be taken up or put off.
#[derive(Clone, Debug, PartialEq)]
pub struct Offer {
    /// The link as it came, which may name a relay.
    pub link: String,
    pub invite: Invite,
    /// The friend who sent it, none where a link was opened.
    pub from: String,
    pub at: i64,
    /// It was put off.
    pub later: bool,
}

impl Offer {
    pub fn read(j: &Json) -> Option<Self> {
        let link = j.get("l")?.str()?;
        let from = j.get_text("f").unwrap_or_default();
        let at = j.get("at").and_then(Json::int).unwrap_or(0);
        Some(Self { link: link.into(), invite: Invite::from_link(link)?, from, at, later: j.get("lt") == Some(&Json::Int(1)) })
    }
    pub fn write(&self) -> Json {
        let mut all = json!({"l": self.link.as_str(), "f": self.from.as_str(), "at": self.at});
        if let (Json::Map(all), true) = (&mut all, self.later) {
            all.set("lt", 1);
        }
        all
    }
}

/// The link in a text that is held until the app is set up: to a circle, or else to a blend.
pub fn link_in(text: &str) -> Option<&str> {
    Circle::link_in(text).or_else(|| Invite::link_in(text))
}

/// A link without the relay it names, and that relay. What cannot be one's host stays in the link, which is then none.
pub fn split_relay(link: &str) -> (&str, Option<String>) {
    let named = link.rfind('@').filter(|at| link.find('#').is_none_or(|hash| hash < *at));
    let relay = named.map(|at| (&link[..at], link[at + 1..].to_lowercase())).filter(|(_, host)| is_relay_host(host));
    relay.map_or((link, None), |(link, host)| (link, Some(host)))
}

pub(crate) fn marked(link: String, relay: Option<&str>) -> String {
    match relay.map(str::to_lowercase).filter(|host| is_relay_host(host)) {
        Some(host) => format!("{link}@{host}"),
        None => link,
    }
}

/// The host a text starts with.
fn host_at(text: &str) -> Option<&str> {
    let label = |from: usize| {
        let run = text.as_bytes()[from..].iter().take(63).take_while(|c| matches!(c, b'a'..=b'z' | b'0'..=b'9' | b'-')).count();
        let run = text[from..from + run].trim_end_matches('-').len();
        (run > 0 && !text[from..].starts_with('-')).then_some(from + run)
    };
    let mut end = label(0)?;
    let mut dots = 0;
    while let Some(next) = text[end..].starts_with('.').then(|| label(end + 1)).flatten() {
        (end, dots) = (next, dots + 1);
    }
    (dots > 0).then_some(())?;
    let port = text[end..].strip_prefix(':').map_or(0, |port| port.bytes().take(5).take_while(u8::is_ascii_digit).count());
    Some(&text[..if port > 0 { end + 1 + port } else { end }])
}

/// Where the first link of a kind starts, and what stands after its mark.
fn first_link(text: &str, mark: &str, good: impl Fn(&str) -> bool) -> Option<(usize, usize)> {
    text.match_indices("https://").find_map(|(at, _)| {
        let site = SITES.iter().find(|site| text[at..].starts_with(*site))?;
        let start = at + site.len() + "/join/#".len() + mark.len();
        let rest = text[at + site.len()..].strip_prefix("/join/#")?.strip_prefix(mark)?;
        good(rest).then_some((at, start))
    })
}

/// Whether a link leads to a circle or space of the app, and nowhere else.
pub(crate) fn is_join_link(link: &str) -> bool {
    SITES.iter().any(|site| link.strip_prefix(site).is_some_and(|rest| rest.starts_with("/join/#")))
}

pub(crate) fn after_hash(link: &str) -> &str {
    let link = split_relay(link).0;
    link.split_once('#').map_or(link, |(_, rest)| rest)
}

pub(crate) fn is_code(c: u8) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_')
}
