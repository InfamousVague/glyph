//! What a face needs when somebody types a name, adds a link, or signs a statement.
use crate::account::profile::{self, accounts, call_sign, links, proof, usernames, worn};
use crate::json::{Json, Map};
use crate::signed::tidy_username;
use crate::text::is_gap;
use crate::{calls, wire};
use std::collections::HashSet;

crate::names! {
    pub enum PhotoChange { Skip, Forget, Small, Own }
}

wire! {
    /// A local preview can still carry a legacy picture border. Its id
    /// must not cross the wire to friends or the relay.
    pub struct WardrobeLook {
        pub decoration: String,
        pub border: String,
        pub banner: String,
        pub name: String,
        pub effect: String,
        pub frame: String,
        pub nameplate: String,
    }
    pub struct WardrobePiece {
        pub kind: String,
        pub id: String,
        pub pack: Option<String>,
        pub price: Option<i64>,
        pub levels: Vec<i64>,
        pub defaults: Vec<String>,
        pub retired: bool,
    }
    pub struct WardrobeLevel {
        pub top: i64,
        pub item: String,
        pub next: Option<i64>,
        pub preview: String,
        pub worn: String,
    }
    pub struct LockedGift {
        pub n: i64,
        pub parts: Vec<LockedGiftPart>,
        pub age: i64,
        pub since: Option<i64>,
        pub phone_since: Option<i64>,
    }
    pub struct LockedGiftPart {
        pub n: i64,
        pub why: String,
        pub friend: Option<String>,
    }
    pub struct ProfileProblem {
        pub unheard: bool,
        pub code: Option<String>,
        pub detail: Option<String>,
    }
    pub struct ComputerRequest {
        pub action: String,
        pub on: bool,
        pub handle: String,
        pub code: String,
        pub invite: Option<String>,
        pub numbers: Vec<String>,
    }
    pub struct BadgeReply {
        pub ids: Vec<String>,
        pub names: Vec<String>,
        pub special: Vec<BadgeList>,
        pub by_name: Vec<BadgeList>,
        pub shown: Vec<BadgeShown>,
        pub shown_by_name: Vec<BadgeShown>,
    }
    pub struct BadgeList {
        pub key: String,
        pub badges: Vec<String>,
    }
    pub struct BadgeShown {
        pub key: String,
        pub value: String,
    }
    pub struct HandleNetwork {
        pub network: String,
        pub sign_in: bool,
        pub soon: bool,
        pub follows: bool,
    }
    pub struct WrittenNumber {
        pub number: String,
        pub whole: bool,
        pub shown: String,
    }
    pub struct ProfileLink {
        pub name: String,
        pub address: String,
        pub problem: Option<String>,
    }
    /// Parsed fields are diagnostic only when a problem is present.
    pub struct ProfileProof {
        pub problem: Option<String>,
        pub bad_line: Option<String>,
        pub did: String,
        pub key: Option<Vec<u8>>,
        pub words: String,
        pub at: Option<i64>,
    }
    pub struct ProfileNote {
        pub at: f64,
        pub duration: f64,
        pub step: u8,
    }

}

impl WardrobeLook {
    fn read(worn: &worn::Worn, border: String) -> Self {
        use worn::Kind::*;
        Self {
            decoration: worn.of(Decoration).into(),
            border,
            banner: worn.of(Banner).into(),
            name: worn.of(Name).into(),
            effect: worn.of(Effect).into(),
            frame: worn.of(Frame).into(),
            nameplate: worn.of(Nameplate).into(),
        }
    }

    fn worn(&self) -> worn::Worn {
        use worn::Kind::*;
        worn::Worn::default()
            .with(Decoration, &self.decoration)
            .with(Frame, &self.frame)
            .with(Banner, &self.banner)
            .with(Name, &self.name)
            .with(Effect, &self.effect)
            .with(Nameplate, &self.nameplate)
    }
}

fn worn_kind(key: &str) -> Option<worn::Kind> {
    worn::Kind::ALL.into_iter().find(|it| it.key() == key)
}

impl WardrobePiece {
    fn style(&self) -> worn::Style<'_> {
        worn::Style {
            kind: &self.kind,
            id: &self.id,
            pack: self.pack.as_deref(),
            price: self.price,
            levels: &self.levels,
            choices: !self.defaults.is_empty(),
            retired: self.retired,
        }
    }
}

/// The browser only hands back the account name and the string-valued
/// public details. The relay can include other fields in the same answer.
pub(super) fn login(said: &Json) -> Json {
    let about = said.get("about").map(super::handles::strings).unwrap_or_default();
    let handle = said
        .get("handle")
        .filter(|value| !value.is_null())
        .map(|value| value.text().map_or_else(|| value.to_string(), |text| text.into_owned()))
        .unwrap_or_default();
    crate::json!({"handle":handle,"about":Json::Map(about)})
}

/// Decode once for both the stored balance and the profile view.
pub(crate) fn locked_gift(got: &Json) -> Option<LockedGift> {
    let n = got.get("n")?.int().filter(|n| *n > 0)?;
    let date = |name| proof::read_time(&format!("{}T00:00:00Z", got.get_str(name)?));
    let parts = got
        .get("list")
        .and_then(Json::list)
        .unwrap_or_default()
        .iter()
        .filter_map(|part| {
            let text = |key| {
                part.get(key).filter(|it| !it.is_null()).map(|it| it.str().map(str::to_owned).unwrap_or_else(|| it.to_string())).unwrap_or_default()
            };
            Some(LockedGiftPart {
                n: part.get("n")?.int()?,
                why: text("why"),
                friend: (part.get_str("until") == Some("friend")).then(|| text("friend")),
            })
        })
        .collect();
    Some(LockedGift { n, parts, age: got.get("age").and_then(Json::int).unwrap_or(30), since: date("since"), phone_since: date("phoneSince") })
}

calls! {
    now {
        pub fn wardrobe_kinds() -> Vec<String> {
            worn::Kind::ALL.into_iter().map(|it| it.key().to_owned()).collect()
        }
        pub fn wardrobe_read(text: &str) -> Option<WardrobeLook> {
            Some(WardrobeLook::read(&worn::Worn::read(&Json::read(text)?)?, String::new()))
        }
        pub fn wardrobe_write(look: WardrobeLook) -> String {
            look.worn().to_json().to_string()
        }
        pub fn wardrobe_wear(look: WardrobeLook, kind: &str, id: &str) -> WardrobeLook {
            match worn_kind(kind) {
                Some(slot) => WardrobeLook::read(&look.worn().with(slot, id), look.border),
                None if kind == "r" => WardrobeLook { border: id.into(), ..look },
                None => look,
            }
        }
        /// Look up a worn id in the bundled catalog, or a build's supplied
        /// pieces. An exact id wins over another piece's level or option.
        pub fn wardrobe_find(kind: &str, id: &str, pieces: Option<Vec<WardrobePiece>>) -> Option<String> {
            if id.is_empty() { return None; }
            let Some(pieces) = pieces else {
                return worn::find(worn_kind(kind)?, id).map(|it|it.id.to_owned());
            };
            let all = || pieces.iter().filter(|it|it.kind == kind);
            let piece = all().find(|it|it.id == id).or_else(||all().find(|it|it.style().is_worn_as(id)))?;
            Some(piece.id.clone())
        }
        /// Stock and prices for the device's matching artwork, read once.
        pub fn wardrobe_stock() -> Vec<WardrobePiece> {
            worn::catalog().map(|it| WardrobePiece {
                kind:it.kind.key().into(), id:it.id.into(), pack:it.pack.map(Into::into), price:it.price,
                levels:it.levels.to_vec(), defaults:it.choices.iter().map(|choice| choice.options[0].into()).collect(),
                retired:it.is_retired,
            }).collect()
        }
        pub fn wardrobe_level(piece: WardrobePiece, level: i64, picked: Vec<String>) -> WardrobeLevel {
            let style = piece.style();
            WardrobeLevel {
                top: style.top_level(), item: style.item_of_level(level), next: style.price_after(level),
                preview: style.worn_as(style.top_level(), &piece.defaults), worn: style.worn_as(level, &picked),
            }
        }
        pub fn wardrobe_held(piece: WardrobePiece, held: Vec<String>) -> i64 {
            piece.style().level_for(&held)
        }
        pub fn wardrobe_matches(piece: WardrobePiece, id: &str) -> bool {
            piece.style().is_worn_as(id)
        }
        pub fn wardrobe_order(pieces: Vec<WardrobePiece>, held: Vec<String>, locked: bool) -> Vec<u32> {
            worn::order(pieces.iter().enumerate().map(|(n, it)| (n as u32, it.style())), &held, locked)
        }
        pub fn wardrobe_sold(pieces: Vec<WardrobePiece>) -> Vec<u32> {
            pieces.iter().enumerate().filter_map(|(n, it)| it.style().sold().then_some(n as u32)).collect()
        }
        /// A null or empty lock clears the previous gift. Unknown fields on a
        /// part cannot accidentally turn it into a gift waiting on a friend.
        pub fn profile_locked_gift(text: &str) -> Option<LockedGift> {
            locked_gift(&Json::read(text)?)
        }
        pub fn profile_gift_record(gift: LockedGift) -> String {
            let parts = gift.parts.into_iter().map(|p| crate::json!({
                "n":p.n,"why":p.why,"until": if p.friend.is_some() {"friend"} else {"grown"}
            }).and("friend", p.friend)).collect::<Vec<_>>();
            crate::json!({"n":gift.n,"list":parts})
                .and("since",gift.since.map(crate::time::day))
                .and("phoneSince",gift.phone_since.map(crate::time::day))
                .and("age",Some(gift.age)).to_string()
        }
        pub fn profile_base58(bytes: &[u8]) -> String {
            crate::money::connect::base58(bytes)
        }
        pub fn profile_unbase58(text: &str) -> Option<Vec<u8>> {
            proof::unbase58(text)
        }
        pub fn profile_time(at: i64) -> String {
            proof::time(at)
        }
        /// Only a transport failure counts as unheard. A server refusal can
        /// carry its own message and code, independently of one another.
        pub fn profile_problem(error: &str, said: &str) -> ProfileProblem {
            let unheard = matches!(error, "connection" | "timeout" | "unreachable");
            let (code, detail) = match error {
                "relay" => {
                    let reply = Json::read(said).unwrap_or_default();
                    (reply.get_text("code"), reply.get_text("err"))
                }
                "lookup" => (None, Some(said.to_owned())),
                "login_timeout" => (None, None),
                _ if unheard => (None, None),
                _ => (Some(error.to_owned()), None),
            };
            ProfileProblem { unheard, code, detail }
        }
        /// An operation can end at the platform boundary too, e.g. if a
        /// connection disappears while a background merge awaits an answer.
        pub fn profile_cancelled(op: &str, unheard: bool, code: Option<&str>) -> bool {
            match op {
                "sync" => unheard,
                "signin" => code == Some("browser"),
                _ => false,
            }
        }
        /// A balance reported by a standalone VPN has the same effect as a
        /// greeting, preserving held items and chain data already in the shop.
        pub fn profile_balance_change(current: i64, reported: i64) -> Option<String> {
            (reported != current).then(|| crate::json!({"dir":"hello","n":reported}).to_string())
        }
        pub fn profile_intro_seen(owner: &str, current: &str, seen: bool) -> bool {
            owner == current && seen
        }
        pub fn handle_texts(way: Option<&str>) -> bool {
            way == Some("text")
        }
        pub fn handle_limit() -> u32 {
            super::handles::MOST as u32
        }
        pub fn profile_kept_code(unheard: bool, code: Option<&str>) -> String {
            if unheard || code == Some("busy") { String::new() } else { code.unwrap_or("refused").to_owned() }
        }
        /// Android's exception wrapper is PlatformException(code, message, details, ...).
        pub fn profile_phone_words(text: &str) -> String {
            text.strip_prefix("PlatformException(").and_then(|it|it.strip_suffix(')'))
                .and_then(|it|it.split_once(',')).and_then(|(_, it)|it.strip_prefix(' '))
                .and_then(|it|it.split_once(", ")).map_or(text, |(message,_)|message).to_owned()
        }
        pub fn profile_phone_error(text: &str, known: bool, code: Option<&str>) -> String {
            crate::json!({"dir":"err","err":profile_phone_words(text)}).and("code",known.then_some(code)).to_string()
        }
        /// Responses to the paired computer keep their released field order.
        /// A text request returns the number accepted by the relay. A code
        /// returns the number from the original request.
        pub fn handle_computer_reply(action: &str, ready: bool, ways: &str, links: &str, listed: bool, handle: &str, left: i64) -> String {
            let map = |value| Json::Map(Json::read(value).unwrap_or_default().into_map());
            match action {
                "state" => crate::json!({"ready":ready,"ways":map(ways),"links":map(links),"listed":listed}),
                "listed" => crate::json!({"dir":"listed","on":listed}),
                "text" => crate::json!({"dir":"text","p":"phone","handle":handle}),
                "code" => crate::json!({"dir":"linked","p":"phone","handle":handle}),
                "unlink" => crate::json!({"dir":"unlinked","p":"phone"}),
                "invite-leave" => crate::json!({"left":left}),
                _ => Json::Null,
            }.to_string()
        }
        pub fn handle_accounts(links: &str) -> String {
            let mut accounts = Json::read(links).unwrap_or_default().into_map();
            accounts.remove("phone");
            Json::Map(accounts).to_string()
        }
        pub fn handle_can_follow(sign_in: bool, soon: bool) -> bool {
            !sign_in && !soon
        }
        pub fn handle_open_networks() -> Vec<u32> {
            handle_networks().iter().enumerate().filter_map(|(n, it)| (!it.soon).then_some(n as u32)).collect()
        }
        pub fn profile_choice_ids() -> Vec<String> {
            let mut used = HashSet::new();
            worn::catalog().filter(|it| !it.choices.is_empty() && used.insert(it.id)).map(|it|it.id.to_owned()).collect()
        }
        pub fn profile_choice_text(saved: Vec<String>) -> String {
            let choices = profile_choice_ids().into_iter().zip(saved)
                .filter(|(_, value)| !value.is_empty()).map(|(id, value)| (id, Json::from(value))).collect();
            Json::Map(Map(choices)).to_string()
        }
        /// The phone exposes a small set of operations to a computer. Even an
        /// unrecognised nested request must never turn into a raw relay frame.
        pub fn handle_computer(text: &str) -> Option<ComputerRequest> {
            let args = Json::read(text)?;
            let what = args.get("what").filter(|it| !it.is_null()).unwrap_or(&args);
            let mut answer = ComputerRequest {
                action: what.get_text("dir")?,
                on: false, handle: String::new(), code: String::new(), invite: None, numbers: vec![],
            };
            match answer.action.as_str() {
                "state" => {}
                "listed" => answer.on = what.get("on").and_then(Json::bool) == Some(true),
                "text" | "code" => {
                    answer.handle = accounts::tidy_number(what.get_str("handle").unwrap_or_default());
                    answer.code = what.get_text("code").unwrap_or_default();
                }
                "unlink" if what.get_str("p") == Some("phone") => {}
                "invite-leave" => {
                    let invite = what.get("invite").and_then(crate::account::invites::Invite::read);
                    let who = what.get("who").and_then(Json::list).filter(|it| it.len() <= 200);
                    if let Some((invite, who)) = invite.zip(who) {
                        answer.invite = Some(invite.to_json().to_string());
                        answer.numbers = who.iter().filter_map(Json::str).map(str::to_owned).collect();
                    }
                }
                _ => return None,
            }
            Some(answer)
        }
        pub fn handle_badge_reply(text: &str) -> BadgeReply {
            let reply = Json::read(text).unwrap_or_default();
            let list = |all: &[Json]| all.iter().filter_map(Json::str).map(str::to_owned).collect::<Vec<_>>();
            let strings = |name| list(reply.get(name).and_then(Json::list).unwrap_or_default());
            let members = |name| reply.get(name).map(Json::members).unwrap_or_default().iter();
            let lists = |name| members(name).filter_map(|(k,v)| Some(BadgeList {key:k.to_lowercase(), badges:list(v.list()?)})).collect();
            let single = |name| members(name).filter_map(|(k,v)| Some(BadgeShown {key:k.to_lowercase(), value:v.str()?.into()})).collect();
            BadgeReply {
                ids: strings("ids"), names: strings("names").into_iter().map(|s|s.to_lowercase()).collect(),
                special: lists("special"), by_name: lists("specialNames"), shown: single("show"), shown_by_name: single("showNames")
            }
        }
        pub fn handle_number_fits(value: &str) -> bool {
            accounts::number(value).as_deref() == Some(value)
        }
        /// Networks in the order the app offers them.
        pub fn handle_networks() -> Vec<HandleNetwork> {
            ["discord", "telegram", "x", "bluesky", "mastodon", "github"]
                .into_iter()
                .enumerate()
                .map(|(i, id)| {
                    let (sign_in, soon) = (i < 3, i >= 3);
                    HandleNetwork { network: id.into(), sign_in, soon, follows: handle_can_follow(sign_in, soon) }
                })
                .collect()
        }
        /// The page of an account where a handle alone names one.
        pub fn handle_page(network: &str, handle: &str) -> Option<String> {
            Some(match network {
                "telegram" => format!("https://t.me/{handle}"),
                "x" => format!("https://x.com/{handle}"),
                "bluesky" => format!("https://bsky.app/profile/{handle}"),
                "github" => format!("https://github.com/{handle}"),
                "mastodon" => {
                    let (name, host) = handle.split_once('@')?;
                    format!("https://{host}/@{name}")
                }
                _ => return None,
            })
        }
        pub fn handle_tidy(typed: &str) -> String {
            tidy_username(typed)
        }
        pub fn handle_fits(network: &str, handle: &str) -> bool {
            handle == tidy_username(handle) && accounts::is_handle(network, handle)
        }
        pub fn handle_key(network: &str, handle: &str) -> String {
            accounts::handle_key(network, handle)
        }
        pub fn handle_split(typed: &str) -> Vec<String> {
            let mut seen = HashSet::new();
            typed.split(|c| is_gap(c) || matches!(c, ',' | ';')).map(tidy_username).filter(|s| !s.is_empty() && seen.insert(s.clone())).collect()
        }
        pub fn handle_number(typed: &str) -> WrittenNumber {
            let number = accounts::tidy_number(typed);
            WrittenNumber { whole: accounts::number(&number).is_some(), shown: accounts::shown(&number), number }
        }
        pub fn handle_text_code(text: &str) -> Option<String> {
            let lower = text.to_lowercase();
            (lower.contains("uplink") || lower.contains("ghost")).then(|| crate::strangers::sign_in_code(text)).flatten()
        }
        pub fn username_hash(name: &str) -> String {
            usernames::name_key(name)
        }
        pub fn username_directory(a: &str, b: &str) -> bool {
            usernames::is_one_directory(a, b)
        }
        pub fn profile_bare(name: &str) -> String {
            profile::bare_name(name).into()
        }
        pub fn profile_mark(picture: &str) -> String {
            profile::mark(picture)
        }
        pub fn profile_banner_fits(picture: &str) -> bool {
            profile::is_banner(picture)
        }
        pub fn profile_photo_fits(picture: &str) -> bool {
            !picture.is_empty() && picture.len() <= profile::MOST_PICTURE && picture.bytes().all(|c| c.is_ascii_alphanumeric() || b"+/=".contains(&c))
        }
        /// The face already holds the decoded pictures. Transfer only comparisons
        /// so repeated greetings never have to copy the same picture over again.
        pub fn profile_photo_change(id: &str, empty: bool, same: bool, marked: bool, has_mark: bool, self_mark: bool) -> PhotoChange {
            if id.is_empty() {return PhotoChange::Skip}
            if empty {return PhotoChange::Forget}
            if has_mark && !self_mark {return PhotoChange::Small}
            if same && !marked {PhotoChange::Skip} else {PhotoChange::Own}
        }
        pub fn profile_link_label(name: &str) -> String {
            profile::one_line(name)
        }
        pub fn profile_link_address(address: &str) -> String {
            links::Link::tidy_address(address)
        }
        pub fn profile_link_problem(name: &str, address: &str) -> Option<String> {
            links::Link::checked(name.into(), address.into()).err().map(|reason| format!("{reason:?}"))
        }
        pub fn profile_links(text: &str) -> Option<Vec<ProfileLink>> {
            Some(
                links::Link::read_all(&Json::read(text)?)?
                    .into_iter()
                    .map(|link| ProfileLink { name: link.name, address: link.address, problem: None })
                    .collect(),
            )
        }
        pub fn profile_score(key: &str) -> String {
            call_sign::score(key)
        }
        pub fn profile_notes(score: &str) -> Option<Vec<ProfileNote>> {
            Some(call_sign::notes(score)?.into_iter().map(|it| ProfileNote { at: it.at, duration: it.long, step: it.step }).collect())
        }
        pub fn profile_did(key: &[u8]) -> Option<String> {
            let key: &[u8; 33] = key.try_into().ok()?;
            matches!(key, [2 | 3, ..]).then(|| proof::did(key))
        }
        pub fn profile_did_key(did: &str) -> Option<Vec<u8>> {
            Some(proof::key_of(did)?.into())
        }
        pub fn profile_statement(text: &str) -> String {
            proof::tidy(text)
        }
        /// Empty, long or marked where the words cannot be signed.
        pub fn profile_refusal(text: &str) -> Option<String> {
            proof::Statement::new(text, &[0; 33], 0).err().map(|it| format!("{it:?}"))
        }
        pub fn profile_to_sign(text: &str, key: &[u8], at: i64) -> Option<String> {
            Some(proof::Statement::new(text, key.try_into().ok()?, at).ok()?.to_sign())
        }
        pub fn profile_proof(text: &str, key: &[u8], at: i64, signature: &[u8]) -> Option<String> {
            Some(proof::Statement::new(text, key.try_into().ok()?, at).ok()?.proof(signature))
        }
        pub fn profile_check(text: &str) -> ProfileProof {
            match proof::check(text) {
                Ok(it) => ProfileProof {
                    problem: None, bad_line: None, did: proof::did(&it.key),
                    key: Some(it.key.into()), words: it.words, at: Some(it.at),
                },
                Err(reason) => {
                    // The released reader kept whatever fields it could read even on failure.
                    let raw = proof::parse(text).unwrap_or_default();
                    let key = proof::key_of(&raw.account);
                    ProfileProof {
                        problem: Some(format!("{reason:?}")), bad_line: raw.bad_line, did: raw.account,
                        key: key.map(Vec::from), words: raw.words, at: key.and_then(|_| proof::read_time(&raw.at)),
                    }
                }
            }
        }
    }
}
