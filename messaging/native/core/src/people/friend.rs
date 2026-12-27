//! Someone in the list of friends by username: how they are kept, and what they say of themself.
use super::listed;
use crate::files::{hex, is_hex};
use crate::json;
use crate::json::{Json, Map};
use crate::relays::address::host_of_home;
use crate::signed::{HomeRecord, WalletWord};
use crate::text::{is_gap, units};

/// How it stands with someone. A text, so that one a newer version knows is kept as it is.
pub const ASKED: &str = "asked";
pub const INVITED: &str = "invited";
pub const YES: &str = "yes";
pub const BLOCKED: &str = "blocked";
/// A friend whose account two others claim to be now.
pub const CONTESTED: &str = "contested";

/// What a relay's directory said of the username someone goes by: that it is theirs, somebody else's, or nobody's.
pub const THEIRS: &str = "ok";
pub const OTHERS: &str = "other";
pub const NOBODYS: &str = "nobody";

pub(super) const PICTURE_MOST: usize = 48_000;
const BANNER_MOST: usize = 12_000;
/// How many accounts someone was before that are kept with them.
pub const WAS_MOST: usize = 8;

/// An account of someone's on another network.
#[derive(Clone, Debug, PartialEq)]
pub struct LinkedAccount {
    pub network: String,
    pub handle: String,
}

/// A link someone put on their profile themself.
#[derive(Clone, Debug, PartialEq)]
pub struct ProfileLink {
    pub label: String,
    pub address: String,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Friend {
    /// The name of their account, which its key makes.
    pub id: String,
    /// In base64.
    pub key: String,
    /// What they are known by here, with their relay after an `@` where that is on a network of its own.
    pub username: String,
    pub name: String,
    pub bio: String,
    pub status: String,
    pub state: String,
    /// Since when it stands so, by whichever device of this account said it.
    pub at: i64,
    pub picture: String,
    pub banner: String,
    pub links: Vec<LinkedAccount>,
    pub own: Vec<ProfileLink>,
    pub cosmetics: Map,
    /// The record of where they live, as they signed it.
    pub home: Option<Json>,
    pub check: String,
    /// The accounts they were before they started over with new keys.
    pub was: Vec<String>,
    pub wallet: Option<WalletWord>,
    /// What they paid to ask, by the number the relay holds it under.
    pub pay: String,
    /// What a newer version keeps of them.
    pub rest: Map,
}

const KEPT: [&str; 18] = ["u", "i", "k", "n", "b", "s", "a", "p", "st", "l", "cx", "h", "ck", "bp", "ol", "w", "sw", "py"];

impl Friend {
    pub fn is(&self, state: &str) -> bool {
        self.state == state
    }

    pub fn read(kept: &Json) -> Option<Self> {
        let map = kept.map()?;
        let must = |name: &str| Some(map.get(name)?.str()?.to_owned());
        let text = |name: &str| map.get(name).and_then(Json::text).unwrap_or_default().into_owned();
        let check = if map.get("ck") == Some(&Json::Bool(true)) { THEIRS.into() } else { text("ck") };
        let was = listed(kept, "w").iter().take(WAS_MOST);
        Some(Self {
            id: must("i")?,
            key: must("k")?,
            username: must("u")?,
            name: text("n"),
            bio: text("b"),
            status: text("st"),
            state: must("s").unwrap_or_else(|| YES.into()),
            at: map.get("a").and_then(Json::whole).unwrap_or(0),
            picture: map.get("p").and_then(|it| picture(it, PICTURE_MOST)).unwrap_or_default(),
            banner: map.get("bp").and_then(|it| picture(it, BANNER_MOST)).unwrap_or_default(),
            links: links(map.get("l")).unwrap_or_default(),
            own: own_links(map.get("ol")).unwrap_or_default(),
            cosmetics: cosmetics(map.get("cx")).unwrap_or_default(),
            home: map.get("h").filter(|it| it.map().is_some()).cloned(),
            check: if [THEIRS, OTHERS, NOBODYS].contains(&&*check) { check } else { String::new() },
            was: was.filter_map(|it| it.str().map(Into::into)).collect(),
            wallet: map.get("sw").and_then(WalletWord::read),
            pay: payment(map.get("py")).unwrap_or_default(),
            rest: Map(map.0.iter().filter(|(name, _)| !KEPT.contains(&&**name)).cloned().collect()),
        })
    }

    /// As they are kept, but for the two pictures (`p` and `bp`), which are long and seldom change.
    pub fn line(&self) -> Map {
        let mut all = Map::default();
        for (name, text) in [("u", &self.username), ("i", &self.id), ("k", &self.key), ("n", &self.name), ("b", &self.bio), ("s", &self.state)] {
            all.set(name, &**text);
        }
        all.set("a", self.at);
        let own = self.own.iter().map(|it| json!({"l": &*it.label, "u": &*it.address})).collect::<Vec<_>>();
        let parts: [(&str, bool, Json); 9] = [
            ("st", !self.status.is_empty(), self.status.clone().into()),
            ("l", !self.links.is_empty(), Map(self.links.iter().map(|it| (it.network.clone(), it.handle.clone().into())).collect()).into()),
            ("cx", !self.cosmetics.0.is_empty(), self.cosmetics.clone().into()),
            ("h", self.home.is_some(), self.home.clone().unwrap_or(Json::Null)),
            ("ck", !self.check.is_empty(), self.check.clone().into()),
            ("ol", !own.is_empty(), own.into()),
            ("w", !self.was.is_empty(), self.was.clone().into()),
            ("sw", self.wallet.is_some(), self.wallet.as_ref().map_or(Json::Null, WalletWord::to_json)),
            ("py", !self.pay.is_empty(), self.pay.clone().into()),
        ];
        all.0.extend(parts.into_iter().filter(|(_, any, _)| *any).map(|(name, _, it)| (name.into(), it)));
        all.0.extend(self.rest.0.iter().cloned());
        all
    }

    /// Whether nothing is said of them that `other` does not say, but for when it was said.
    pub fn is_same(&self, other: &Self) -> bool {
        *self == Self { at: self.at, ..other.clone() }
    }

    /// The addresses they live at.
    pub fn homes(&self) -> Vec<&str> {
        self.home.iter().flat_map(|it| listed(it, "h")).filter_map(Json::str).collect()
    }

    pub fn home_count(&self) -> i64 {
        self.home.as_ref().and_then(|it| it.get("n")?.int()).unwrap_or(0)
    }

    /// The host of the relay they are on; empty where none is known.
    pub fn home_host(&self) -> String {
        self.homes().into_iter().find_map(host_of_home).unwrap_or_default()
    }

    /// Takes the record of where they live that `said` is, if it is theirs and newer than the one held.
    pub fn take_home(&mut self, said: Option<&Json>, now: i64) -> bool {
        let Some(new) = said.and_then(|it| HomeRecord::check(it, now, Some(&self.id), Some(&self.key))) else { return false };
        // The one held was good when it came, whatever has run out since.
        let at = |it: &Json| it.get("t").and_then(Json::int).unwrap_or(0);
        let held = self.home.as_ref().and_then(|it| HomeRecord::check(it, at(it), Some(&self.id), Some(&self.key)));
        let newer = held.is_none_or(|held| new.is_newer_than(&held));
        if newer {
            self.home = Some(new.to_json());
        }
        newer
    }

    /// Takes what their profile said. What it did not say stays as it was.
    pub fn take(&mut self, said: Said) {
        let texts = [(&mut self.name, said.name), (&mut self.bio, said.bio), (&mut self.status, said.status)];
        for (mine, said) in texts.into_iter().chain([(&mut self.picture, said.picture), (&mut self.banner, said.banner)]) {
            if let Some(said) = said {
                *mine = said;
            }
        }
        self.links = said.links.unwrap_or_else(|| std::mem::take(&mut self.links));
        self.own = said.own.unwrap_or_else(|| std::mem::take(&mut self.own));
        self.cosmetics = said.cosmetics.unwrap_or_else(|| std::mem::take(&mut self.cosmetics));
    }
}

/// What someone's profile says of them, each only where it was said.
#[derive(Default)]
pub struct Said {
    pub name: Option<String>,
    pub bio: Option<String>,
    pub status: Option<String>,
    pub picture: Option<String>,
    pub banner: Option<String>,
    pub links: Option<Vec<LinkedAccount>>,
    pub own: Option<Vec<ProfileLink>>,
    pub cosmetics: Option<Map>,
}

impl Said {
    pub fn read(body: &Json) -> Self {
        let text = |name: &str| Some(body.get(name)?.text()?.into_owned());
        let photo = |name: &str| body.get(name).and_then(|it| picture(it, PICTURE_MOST));
        let sharp = photo("pp").filter(|it| !it.is_empty());
        Self {
            name: text("n"),
            bio: text("b"),
            status: text("st"),
            // A profile that says a status says a picture too, where there is one.
            picture: sharp.or_else(|| photo("p")).or_else(|| body.get("st").map(|_| String::new())),
            banner: body.get("bp").filter(|it| it.text().is_some()).map(|it| picture(it, BANNER_MOST).unwrap_or_default()),
            links: links(body.get("l")),
            own: own_links(body.get("ol")),
            cosmetics: cosmetics(body.get("cx")),
        }
    }
}

/// A picture in base64, or none at all, which is an empty text.
fn picture(json: &Json, most: usize) -> Option<String> {
    let fits = |it: &&str| it.len() <= most && it.bytes().all(|c| c.is_ascii_alphanumeric() || b"+/=".contains(&c));
    json.str().filter(fits).map(Into::into)
}

/// Whether a banner can go with a profile.
pub fn is_banner(it: &str) -> bool {
    !it.is_empty() && picture(&it.into(), BANNER_MOST).is_some()
}

pub fn payment(json: Option<&Json>) -> Option<String> {
    json?.str().filter(|it| is_hex(it, 32)).map(Into::into)
}

fn links(json: Option<&Json>) -> Option<Vec<LinkedAccount>> {
    let one = |(network, handle): &(String, Json)| {
        let handle = handle.str().filter(|it| units::length(it) <= 80)?;
        Some(LinkedAccount { network: network.clone(), handle: handle.into() })
    };
    Some(json?.map()?.0.iter().take(12).filter_map(one).collect())
}

/// What is worn, by the short name of each kind: only the kinds there are, and only what is written as a piece's name is.
fn cosmetics(json: Option<&Json>) -> Option<Map> {
    let said = json?.map()?;
    let is_piece = |it: &&str| {
        let fits = |c: u8| c.is_ascii_lowercase() || c.is_ascii_digit();
        (1..=40).contains(&it.len()) && fits(it.as_bytes()[0]) && it.bytes().all(|c| fits(c) || c == b'-')
    };
    let worn = |kind: &str| Some((kind.to_owned(), Json::from(said.get(kind)?.str().filter(is_piece)?)));
    Some(Map(["d", "fr", "bn", "ne", "pe", "np"].into_iter().filter_map(worn).collect()))
}

const LINKS_MOST: usize = 5;
const LABEL_MOST: usize = 24;
const ADDRESS_MOST: usize = 200;

/// The links someone put on their profile, by the rules they are typed by, one of each address.
fn own_links(json: Option<&Json>) -> Option<Vec<ProfileLink>> {
    let mut all = Vec::<ProfileLink>::new();
    for it in json?.list()?.iter().take(4 * LINKS_MOST) {
        let text = |name: &str| it.get(name).and_then(Json::str);
        let Some((label, address)) = text("l").zip(text("u")) else { continue };
        let label = label.split(is_gap).filter(|word| !word.is_empty()).collect::<Vec<_>>().join(" ");
        if all.len() < LINKS_MOST && is_label(&label) && is_https(address) && all.iter().all(|had| had.address != address) {
            all.push(ProfileLink { label, address: address.into() });
        }
    }
    Some(all)
}

/// Whether a letter is one that is not drawn: it turns the text around it, or hides in it.
fn is_unseen(c: char) -> bool {
    matches!(c, '\0'..='\u{1f}' | '\u{7f}'..='\u{9f}' | '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2060}'..='\u{2069}' | '\u{feff}')
}

fn is_label(label: &str) -> bool {
    (1..=LABEL_MOST).contains(&label.chars().count()) && !label.contains(is_unseen)
}

/// Whether an address says plainly which site it goes to: no name before it, nothing spelled with a `%` in it, and no
/// port but the usual one.
fn is_https(address: &str) -> bool {
    let Some(rest) = address.strip_prefix("https://") else { return false };
    let site = rest.split(['/', '?', '#']).next().unwrap_or("");
    let site = site.strip_suffix(":443").unwrap_or(site);
    let label = |it: &str, most: usize| {
        let plain = |c: u8| c.is_ascii_alphanumeric();
        (1..=most).contains(&it.len()) && it.bytes().all(|c| plain(c) || c == b'-') && !it.starts_with('-') && !it.ends_with('-')
    };
    let Some((names, last)) = site.rsplit_once('.') else { return false };
    let ends = label(last, 24) && last.len() > 1 && last.as_bytes()[0].is_ascii_alphabetic();
    let plain = !address.contains(|c| is_unseen(c) || is_gap(c) || c == '\\') && units::length(address) <= ADDRESS_MOST;
    plain && ends && site.len() <= 100 && names.split('.').all(|it| label(it, 63))
}

/// A list of friends as it is kept, without what is none.
pub fn read_list(kept: &str) -> Vec<Friend> {
    Json::read(kept).as_ref().and_then(Json::list).unwrap_or_default().iter().filter_map(Friend::read).collect()
}

/// A mark that says two texts are the same, of any length.
pub fn mark(text: &str) -> String {
    hex(&crate::crypto::sha256(text.as_bytes()))
}
