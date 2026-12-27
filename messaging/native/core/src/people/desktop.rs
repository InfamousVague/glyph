//! The phone's list, also used by a paired computer which has no identity of its own.
//! Displaying a wallet or a home record here never verifies it. Only the signed records
//! in the account's list can be used for payments or forwarding.
use super::friend::{ASKED, BLOCKED, CONTESTED, Friend, INVITED, YES};
use super::introductions::{IntroRole, IntroRow};
use super::list::{self, Gone};
use super::{No, WalletSaid};
use crate::account::profile::links::Link;
use crate::files::hex;
use crate::json::{Json, Map};
use crate::running::{Core, Kept};
use crate::signed::{is_username, tidy_username};
use crate::text::units;
use crate::{calls, json, names, wire};
use std::collections::{BTreeMap, HashSet};

names! {
    pub enum BuddySaveState { Idle, Waiting, Writing, Again }
    pub enum BuddySaveEvent { Changed, Begin, Finish }
    pub enum BuddyCommand {
        List, Introductions, Lookup, Add, Accept, Decline, Remove, Block, Unblock, Share, Activity, Unknown,
    }
    pub enum BuddyFound { Nobody, You, Someone, Elsewhere }
    pub enum BuddyIntroAction { Ask, Offer, Accept, Close }
}
wire! {
    pub struct BuddyIdentities {
        pub first: Vec<u32>,
        pub blocked: Vec<String>,
    }
    pub struct BuddySaveStep {
        pub state: BuddySaveState,
        pub schedule: bool,
    }
    pub struct BuddyIntroCommand {
        pub action: BuddyIntroAction,
        pub id: String,
        pub question: String,
        pub friends: Vec<String>,
        pub candidate: String,
        pub note: String,
    }
    pub struct BuddyCall {
        pub command: BuddyCommand,
        pub id: String,
        pub username: String,
        pub key: String,
        pub prefix: Option<String>,
        pub activity: String,
        pub stamp: Option<String>,
        pub introductions: bool,
    }
    pub struct BuddyReply {
        pub cards: Option<Vec<BuddyCard>>,
        pub snapshot: Option<String>,
        pub changed: bool,
        pub buddy: Option<BuddyCard>,
        pub stamp: Option<String>,
        pub found: BuddyFound,
        pub activity: Option<String>,
        pub introductions: Option<String>,
    }

    pub struct BuddyCard {
        pub username: String,
        pub id: String,
        pub key: String,
        pub name: String,
        pub bio: String,
        pub state: String,
        pub at: i64,
        pub picture: String,
        pub status: String,
        pub links: Vec<Kept>,
        pub cosmetics: String,
        pub home: Option<String>,
        pub check: String,
        pub banner: String,
        pub own: Vec<Kept>,
        pub was: Vec<String>,
        pub wallet: Option<String>,
        pub pay: String,
    }
    pub struct BuddyIndexEntry {
        pub username: String,
        pub state: String,
        pub at: i64,
        pub beyond: bool,
        pub was: Vec<String>,
    }
    pub struct BuddyName {
        pub username: String,
        pub standing: Option<u32>,
        pub blocked: Option<u32>,
        pub address: Option<u32>,
        pub blocked_address: bool,
    }
    pub struct BuddyIndex {
        pub friends: Vec<u32>,
        pub invited: Vec<u32>,
        pub asked: Vec<u32>,
        pub blocked: Vec<u32>,
        pub contested: Vec<u32>,
        pub shown: Vec<u32>,
        pub rooms: Vec<u32>,
        pub names: Vec<BuddyName>,
        pub blocked_addresses: Vec<String>,
        pub formerly: Vec<String>,
    }
    pub struct PairedIntroductions {
        pub owner: String,
        pub mine: String,
        pub items: Vec<IntroRow>,
    }
    pub struct BuddyHandover {
        pub device: Option<String>,
        pub buddies: Option<String>,
        pub gone: String,
        pub whole: bool,
        pub have: Option<String>,
    }
    pub struct BuddyOwner {
        pub address: Option<String>,
        pub account_name: String,
        pub mine: Option<Vec<u8>>,
        pub lists: String,
        pub username: String,
        pub name: String,
        pub bio: String,
        pub id: Option<String>,
    }
    pub struct DirectoryShare {
        pub index: u32,
        pub of: u32,
    }
}

fn text(j: &Json, key: &str) -> String {
    j.get(key).filter(|v| !v.is_null()).map(Json::displayed).unwrap_or_default()
}

impl BuddyCard {
    fn read(j: &Json) -> Option<Self> {
        let f = Friend::read(j)?;
        let map = |name| j.get(name).filter(|it| it.map().is_some()).map(ToString::to_string);
        Some(Self {
            username: f.username,
            id: f.id,
            key: f.key,
            name: text(j, "n"),
            bio: text(j, "b"),
            state: if j.get("s").is_none_or(Json::is_null) { f.state } else { text(j, "s") },
            at: f.at,
            // The legacy desktop copy accepts any short text for a picture. Incoming
            // profile updates and the durable list still check that it is base64.
            picture: j.get_str("p").filter(|p| units::length(p) <= super::friend::PICTURE_MOST).unwrap_or_default().into(),
            status: text(j, "st"),
            links: f.links.into_iter().map(|l| Kept { name: l.network, value: l.handle }).collect(),
            cosmetics: Json::Map(f.cosmetics).to_string(),
            home: map("h"),
            check: f.check,
            banner: f.banner,
            own: j.get("ol").and_then(Link::read_all).unwrap_or_default().into_iter().map(|l| Kept { name: l.name, value: l.address }).collect(),
            was: f.was,
            wallet: map("sw"),
            pay: f.pay,
        })
    }

    /// Maintain the key order of the old paired-desktop response. Its stamp covers the exact bytes.
    fn write(self, undated: bool) -> Json {
        let mut out = json!({"u":self.username,"i":self.id,"k":self.key,"n":self.name,"b":self.bio,"s":self.state}).into_map();
        if !undated {
            out.set("a", self.at);
        }
        if !self.picture.is_empty() {
            out.set("p", self.picture);
        }
        if !self.status.is_empty() {
            out.set("st", self.status);
        }
        if !self.links.is_empty() {
            out.set("l", Map(self.links.into_iter().map(|it| (it.name, it.value.into())).collect()));
        }
        if let Some(cx) = Json::read(&self.cosmetics).filter(|j| !j.members().is_empty()) {
            out.set("cx", cx);
        }
        if let Some(home) = self.home.as_deref().and_then(Json::read) {
            out.set("h", home);
        }
        if !self.check.is_empty() {
            out.set("ck", self.check);
        }
        if !self.banner.is_empty() {
            out.set("bp", self.banner);
        }
        if !self.own.is_empty() {
            out.set("ol", self.own.into_iter().map(|l| json!({"l":l.name,"u":l.value})).collect::<Vec<_>>());
        }
        if !self.was.is_empty() {
            out.set("w", self.was);
        }
        if let Some(wallet) = self.wallet.as_deref().and_then(Json::read) {
            out.set("sw", wallet);
        }
        if !self.pay.is_empty() {
            out.set("py", self.pay);
        }
        Json::Map(out)
    }
}

fn introduction(j: &Json) -> Option<IntroRow> {
    let role = match j.get_str("role")? {
        "mutual" => IntroRole::Mutual,
        "guest" => IntroRole::Guest,
        _ => IntroRole::Asker,
    };
    Some(IntroRow {
        id: j.get_text("id")?,
        at: j.get("at")?.int()?,
        role,
        question: j.get_text("q")?,
        friend: j.get_text("friend")?,
        friend_name: j.get_text("name")?,
        note: text(j, "note"),
        candidate_name: text(j, "candidateName"),
        approved: j.get("approved").and_then(Json::bool) == Some(true),
        connected: j.get("connected").and_then(Json::bool) == Some(true),
        username: text(j, "username"),
        peer: text(j, "match"),
    })
}

fn for_desktop(item: IntroRow, mine: &str) -> Json {
    let role = match item.role {
        IntroRole::Mutual => "mutual",
        IntroRole::Guest => "guest",
        IntroRole::Asker => "asker",
    };
    let mut row =
        json!({"id":item.id, "at":item.at, "role":role,"q":item.question,"friend":item.friend,"name":item.friend_name,"mine":mine}).into_map();
    if !item.note.is_empty() {
        row.set("note", item.note);
    }
    if !item.candidate_name.is_empty() {
        row.set("candidateName", item.candidate_name);
    }
    if item.approved {
        row.set("approved", true);
    }
    if item.connected {
        row.set("connected", true);
    }
    if !item.username.is_empty() {
        row.set("username", item.username);
        row.set("match", item.peer);
    }
    Json::Map(row)
}

/// A paired computer ignores last-heard times and the order in which people joined the list.
fn for_stamp(mut cards: Vec<BuddyCard>) -> Json {
    cards.sort_by(|a, b| a.id.encode_utf16().cmp(b.id.encode_utf16()));
    Json::List(cards.into_iter().map(|it| it.write(true)).collect())
}

const POLL: &str = "people: paired desktop";
const POLL_EVERY: i64 = 20 * crate::time::SECOND;

fn desktop_due(core: &mut Core) {
    core.people.desktop_due = true;
    core.later(POLL, POLL_EVERY, desktop_due);
}

calls! {
    now {
        /// Only one write may run and one may wait. A waiting write takes the
        /// latest snapshot when the key store becomes available, even on failure.
        pub fn buddy_save_step(state: BuddySaveState, event: BuddySaveEvent) -> BuddySaveStep {
            use BuddySaveEvent::*;
            use BuddySaveState::*;
            let (state, schedule) = match (state, event) {
                (Idle, Changed) => (Waiting, true),
                (Writing, Changed) => (Again, true),
                (Waiting, Begin) => (Writing, false),
                (Writing, Finish) => (Idle, false),
                (Again, Finish) => (Waiting, false),
                _ => (state, false),
            };
            BuddySaveStep { state, schedule }
        }
        pub fn buddy_waiting(requests: u32, items: Vec<IntroRow>) -> u32 {
            requests + items.iter().filter(|item| {
                super::choices::introduction_waits(item.role, !item.note.is_empty(), item.approved, item.connected)
            }).count() as u32
        }
        pub fn buddy_intros_open(open: bool, mine: &str, current: &str) -> bool {
            open && mine == current
        }
        /// A successful introduction leads to a chat only while the agreed
        /// username still leads to the same accepted account.
        pub fn buddy_intro_peer(id: &str, items: Vec<IntroRow>, standing: Vec<Kept>) -> Option<String> {
            let item = items.into_iter().find(|it| it.id == id)?;
            let name = tidy_username(&item.username);
            (!item.peer.is_empty() && standing.iter().any(|s| s.name == name && s.value == item.peer)).then_some(item.peer)
        }
        pub fn buddy_intro_request(owner: Option<&str>, mine: &str, command: BuddyIntroCommand) -> String {
            use BuddyIntroAction::*;
            let action = match command.action {
                Ask => "ask",
                Offer => "offer",
                Accept => "accept",
                Close => "close",
            };
            let mut data = json!({"action":action, "owner":owner, "mine":mine}).into_map();
            match command.action {
                Ask => {
                    data.set("q", units::trim(&command.question));
                    data.set("ids", super::introductions::recipients(command.friends));
                }
                Offer => {
                    data.set("id", command.id);
                    data.set("candidate", command.candidate);
                    data.set("note", command.note);
                }
                Accept | Close => data.set("id", command.id),
            }
            Json::Map(data).to_string()
        }
        pub fn buddy_kept_names(owner: Option<&str>) -> Vec<String> {
            let mut keys = ["buddies_gone", "me_untold", "name_watch", "friend_devices"].map(String::from).to_vec();
            if let Some(id) = owner {
                keys.extend(["vouches", "introductions", "buddies_wallet", "buddies_home_told2"].map(|key| format!("{key}:{id}")));
            }
            keys
        }
        pub fn buddy_wallet(wallet: Option<WalletSaid>, chain: i64) -> Option<String> {
            wallet.filter(|w| w.chain == chain).map(|w| w.address)
        }
        pub fn buddy_found(no: Option<No>) -> Option<BuddyFound> {
            Some(match no {
                None => BuddyFound::Someone,
                Some(No::You) => BuddyFound::You,
                Some(No::Elsewhere) => BuddyFound::Elsewhere,
                Some(No::Trouble) => return None,
                _ => BuddyFound::Nobody,
            })
        }
        /// Requests sent by a paired computer use the original short field names.
        pub fn buddy_phone_request(
            command: BuddyCommand, id: Option<&str>, username: Option<&str>, key: Option<&str>, extra: Option<&str>, stamp: Option<&str>,
        ) -> String {
            use BuddyCommand::*;
            let id = id.unwrap_or_default();
            let u = username.unwrap_or_default();
            let extra = extra.and_then(Json::read);
            match command {
                List => json!({"op":"list"}).and("have",stamp),
                Introductions => {
                    let mut request = json!({"op":"introductions"}).into_map();
                    request.0.extend(extra.unwrap_or_default().into_map().0);
                    Json::Map(request)
                }
                Lookup => json!({"op":"lookup","u":u}),
                Add => json!({"op":"add","u":u}).and("kp",key),
                Accept => json!({"op":"accept","id":id}),
                Decline => json!({"op":"decline","id":id}),
                Remove => json!({"op":"remove","id":id}),
                Block => json!({"op":"block","id":id,"u":u,"k":key.unwrap_or_default()}),
                Unblock => json!({"op":"unblock","id":id}),
                Share => json!({"op":"share"}),
                Activity => json!({"op":"ga","ga":extra}),
                Unknown => Json::default(),
            }.to_string()
        }
        /// A remote introduction must still be for this account and username.
        pub fn buddy_intro_command(request: &str, owner: Option<&str>, mine: &str, available: bool) -> Option<BuddyIntroCommand> {
            let j = Json::read(request)?;
            let right = match j.get("owner") {
                None | Some(Json::Null) => owner.is_none(),
                Some(value) => owner.is_some() && owner == value.str(),
            };
            if !available || !right || j.get_str("mine") != Some(mine) { return None; }
            use BuddyIntroAction::*;
            let id = j.get_text("id");
            let action = match j.get_str("action")? {
                "ask" if j.get_str("q").is_some() && j.get("ids")?.list().is_some() => Ask,
                "offer" if id.is_some() && j.get_str("candidate").is_some() && j.get_str("note").is_some() => Offer,
                "accept" if id.is_some() => Accept,
                "close" if id.is_some() => Close,
                _ => return None,
            };
            Some(BuddyIntroCommand {
                action, id: id.unwrap_or_default(), candidate: text(&j, "candidate"), note: text(&j, "note"),
                question: text(&j, "q"),
                friends: j.get("ids").and_then(Json::list).unwrap_or_default().iter().filter_map(Json::str).map(str::to_owned).collect(),
            })
        }
        pub fn buddy_phone_read(request: &str) -> BuddyCall {
            use BuddyCommand::*;
            let j = Json::read(request).unwrap_or_default();
            let command = match j.get_str("op") {
                Some("list") => List,
                Some("introductions") => Introductions,
                Some("lookup") => Lookup,
                Some("add") => Add,
                Some("accept") => Accept,
                Some("decline") => Decline,
                Some("remove") => Remove,
                Some("block") => Block,
                Some("unblock") => Unblock,
                Some("share") => Share,
                Some("ga") => Activity,
                _ => Unknown,
            };
            let id = if command != Block && j.get("id").is_none_or(Json::is_null) { "null".into() } else { text(&j, "id") };
            BuddyCall {
                command, id, username: text(&j, "u"), key: text(&j, "k"), prefix: j.get_text("kp"),
                activity: j.get("ga").unwrap_or(&Json::Null).to_string(), stamp: j.get_text("have"),
                introductions: matches!(command, List | Introductions),
            }
        }
        /// Lists can be stamped. A lookup or an accepted friend returns only the
        /// requested result and the list, never the phone's activity or introductions.
        pub fn buddy_phone_answer(
            request: BuddyCall, cards: Vec<BuddyCard>, found: Option<&str>, buddy: Option<BuddyCard>, activity: &str, introductions: &str,
        ) -> String {
            use BuddyCommand::*;
            let list = cards.into_iter().map(|b| b.write(false)).collect::<Vec<_>>();
            let intro = matches!(request.command, List | Introductions).then(|| Json::read(introductions).unwrap_or_default());
            let answer = match request.command {
                Lookup => json!({"found":found,"list":list}),
                Add | Accept => json!({"buddy":buddy.map(|it| it.write(false)),"list":list}),
                _ => json!({"list":list,"ga":Json::read(activity)}).and("introductions", intro),
            }.to_string();
            if request.command == List {
                crate::pair::texts::pair_stamped(request.stamp.as_deref(), &answer).unwrap_or(answer)
            } else {
                answer
            }
        }
        pub fn buddy_desktop_read(answer: &str, previous: Option<&str>) -> BuddyReply {
            let j = Json::read(answer).unwrap_or_default();
            let list = j.get("list").filter(|it| it.list().is_some());
            let snapshot = list.map(ToString::to_string);
            let changed = snapshot.is_some() && snapshot.as_deref() != previous;
            let found = match j.get_str("found") {
                Some("someone") => BuddyFound::Someone,
                Some("you") => BuddyFound::You,
                Some("elsewhere") => BuddyFound::Elsewhere,
                _ => BuddyFound::Nobody,
            };
            BuddyReply {
                cards: list.and_then(Json::list).map(|all| all.iter().filter_map(BuddyCard::read).collect()),
                snapshot, changed, found,
                buddy: j.get("buddy").and_then(BuddyCard::read),
                stamp: j.get_text("stamp"),
                activity: j.get("ga").filter(|it| it.map().is_some()).map(ToString::to_string),
                introductions: j.get("introductions").map(ToString::to_string),
            }
        }
        pub fn buddy_card(text: &str) -> Option<BuddyCard> {
            BuddyCard::read(&Json::read(text)?)
        }
        pub fn buddy_write(card: BuddyCard, undated: bool) -> String {
            card.write(undated).to_string()
        }
        /// Removals travel only between matching identities. An old computer can send a JSON string or an object.
        pub fn buddy_handover_read(what: &str, id: Option<&str>) -> BuddyHandover {
            let ask = Json::read(what).unwrap_or_default();
            let same = match ask.get("id") {
                None | Some(Json::Null) => id.is_none(),
                Some(who) => id.is_some() && who.str() == id,
            };
            let gone = ask.get("gone").filter(|_| same).map(|it| it.str().map(str::to_owned).unwrap_or_else(|| it.to_string()));
            BuddyHandover {
                device: ask.get_text("hd"),
                buddies: ask.get_text("buddies").filter(|s| !s.is_empty()),
                gone: Gone::read(gone.as_deref().unwrap_or_default()).write(),
                whole: ask.get_str("only") != Some("buddies"),
                have: ask.get_text("have"),
            }
        }
        /// A full handover carries the identity and optionally the old chat store. A list-only answer
        /// can instead be just a stamp. Both say which account is signed in, even on an unchanged list.
        pub fn buddy_handover_answer(
            owner: BuddyOwner, cards: Vec<BuddyCard>, have: Option<&str>, list: &str, gone: &str, scalar: Option<&[u8]>, chats: Option<&[u8]>,
        ) -> Option<String> {
            let account = if let Some(address) = owner.address {
                json!({"a":address,"u":owner.account_name})
                    .and("m", owner.mine.as_deref().map(hex))
                    .and("l", (!owner.lists.is_empty()).then_some(owner.lists))
            } else {
                json!({"a":"","u":""})
            };
            let me = json!({"u":owner.username,"n":owner.name,"b":owner.bio}).and("id", owner.id);
            let reply = if let Some(secret) = scalar {
                let history = match chats {
                    Some(text) => Some(Json::read(std::str::from_utf8(text).ok()?)?),
                    None => None,
                };
                json!({"scalar":hex(secret),"buddies":list}).and("chats", history).and("me", Some(me)).and("account", Some(account))
            } else {
                let stamp = crate::pair::texts::stamp(&for_stamp(cards));
                let answer = if have == Some(&stamp) {
                    json!({"same":1})
                } else {
                    json!({"buddies":list,"gone":Json::read(gone)?})
                };
                answer.and("stamp", Some(stamp)).and("account", Some(account)).and("me", Some(me))
            };
            Some(reply.to_string())
        }
        pub fn buddies_gone(text: &str) -> String {
            Gone::read(text).write()
        }
        /// Which username someone stands for and which conversation an address opens
        /// need not have the same answer. The latter uses the last accepted id, even
        /// when a different one is newer. A contest also keeps an address unblocked.
        pub fn buddy_index(all: Vec<BuddyIndexEntry>) -> BuddyIndex {
            let mut names = BTreeMap::new();
            let mut friends = vec![];
            let mut invited = vec![];
            let mut asked = vec![];
            let mut blocked = vec![];
            let mut contested = vec![];
            let mut disputes = BTreeMap::new();
            for (i, b) in (0u32..).zip(&all) {
                let username = b.username.to_lowercase();
                let at = names.entry(username.clone()).or_insert_with(|| BuddyName {
                    username,
                    standing: None,
                    blocked: None,
                    address: None,
                    blocked_address: false,
                });
                match b.state.as_str() {
                    YES => {
                        friends.push(i);
                        at.address = Some(i);
                    }
                    INVITED => invited.push(i),
                    ASKED => asked.push(i),
                    BLOCKED => {
                        blocked.push(i);
                        at.blocked.get_or_insert(i);
                    }
                    CONTESTED => {
                        contested.push(i);
                        disputes.insert(at.username.clone(), i);
                    }
                    _ => {}
                }
            }
            let shown: Vec<_> = list::shown(friends.iter().map(|&i| {
                let it = &all[i as usize];
                (it.username.as_str(), it.at)
            }))
            .into_iter()
            .map(|i| friends[i as usize])
            .collect();
            for &i in &shown {
                let b = &all[i as usize];
                if let Some(at) = names.get_mut(&b.username.to_lowercase()) {
                    at.standing = Some(i);
                }
            }
            for at in names.values_mut() {
                at.address = at.address.or_else(|| disputes.get(&at.username).copied());
                at.blocked_address = at.blocked.is_some() && at.address.is_none();
            }
            let rooms = shown.iter().copied().filter(|&i| !all[i as usize].beyond).collect();
            let blocked_addresses = blocked.iter().filter_map(|&i| {
                let name = &all[i as usize].username;
                names.get(&name.to_lowercase()).filter(|it| it.blocked_address).map(|_| format!("@{name}"))
            }).collect();
            let formerly = all.into_iter().flat_map(|b| b.was).collect();
            BuddyIndex { friends, invited, asked, blocked, contested, shown, rooms, names: names.into_values().collect(), blocked_addresses, formerly }
        }
        /// A duplicate identity keeps the first row's block status.
        pub fn buddy_identities(people: Vec<Kept>) -> BuddyIdentities {
            let first = buddy_id_indices(people.iter().map(|it| it.name.as_str()).collect());
            let blocked = first.iter().map(|&i| &people[i as usize]).filter(|p| p.value == BLOCKED).map(|p| p.name.clone()).collect();
            BuddyIdentities { first, blocked }
        }
        pub fn buddy_checked(check: &str) -> bool {
            check == super::friend::THEIRS
        }
        pub fn buddy_apart(beyond: bool, talks: bool) -> bool {
            beyond && talks
        }
        pub fn buddy_id_indices(ids: Vec<&str>) -> Vec<u32> {
            let mut seen = HashSet::new();
            (0u32..).zip(ids).filter_map(|(i, id)| seen.insert(id).then_some(i)).collect()
        }
        pub fn buddy_address(address: &str) -> Option<String> {
            Some(address.strip_prefix('@')?.to_lowercase())
        }
        pub fn buddy_introductions(owner: &str, mine: &str, items: Vec<IntroRow>) -> String {
            let rows = items.into_iter().map(|it| for_desktop(it, mine)).collect::<Vec<_>>();
            json!({"owner":owner,"mine":mine,"items":rows}).to_string()
        }
        pub fn buddy_introductions_read(text: &str) -> Option<PairedIntroductions> {
            let j = Json::read(text)?;
            let items = j.get("items")?.list()?.iter().filter_map(introduction).collect();
            Some(PairedIntroductions { owner: j.get_text("owner")?, mine: j.get_text("mine")?, items })
        }
        pub fn buddy_introducible(mine: &str, shown: Vec<&str>, blocked: Vec<&str>) -> Vec<u32> {
            let blocked: HashSet<_> = blocked.into_iter().map(str::to_lowercase).collect();
            (0u32..)
                .zip(shown)
                .filter_map(|(i, name)| (is_username(name) && name != mine && !blocked.contains(&tidy_username(name))).then_some(i))
                .collect()
        }
        pub fn buddy_directory_share(device: &str, siblings: Vec<&str>) -> DirectoryShare {
            if device.is_empty() {
                return DirectoryShare { index: 0, of: 1 };
            }
            let mut siblings = siblings.into_iter().chain([device]).filter(|d| !d.is_empty()).collect::<Vec<_>>();
            siblings.sort_unstable_by(|a, b| a.encode_utf16().cmp(b.encode_utf16()));
            siblings.dedup();
            DirectoryShare { index: siblings.iter().position(|&d| d == device).unwrap_or_default() as u32, of: siblings.len() as u32 }
        }
    }
    turn {
        /// Start once the initial list has arrived. Stop when the paired view closes.
        /// Device changes affect directory lookup sharing. An unchanged share
        /// must not republish this profile on every contact lookup.
        pub fn buddy_profile_devices(core: &mut Core, index: u32, count: u32) {
            let share = Some((index, count));
            if core.people.profile_devices != share {
                core.people.profile_devices = share;
                crate::me::profile_devices(core, index, count);
            }
        }
        pub fn desktop_friends_poll(core: &mut Core, open: bool) {
            if open {
                core.later(POLL, POLL_EVERY, desktop_due);
            } else {
                core.not_later(POLL);
                core.people.desktop_due = false;
            }
        }
    }
    feed {
        pub fn desktop_friends_due(core: &Core, _first: bool) -> Option<bool> {
            core.people.desktop_due.then_some(true)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::friends;
    use crate::friends::groups::{phone_group_draft, phone_group_save};

    /// Recorded with Flutter before switching the paired desktop and the phone record adapters.
    fn before() -> Json {
        Json::read(include_str!("../../vectors/people_desktop_v1.json")).unwrap()
    }

    /// Standalone host callbacks and delayed key-store writes, captured before the move.
    fn updates() -> Json {
        Json::read(include_str!("../../vectors/people_updates_v1.json")).unwrap()
    }

    #[test]
    fn a_block_belongs_to_the_first_record_and_a_check_to_its_request() {
        let cases: serde_json::Value = serde_json::from_str(include_str!("../../vectors/net_handles_v1.json")).unwrap();
        for row in cases["flags"].as_array().unwrap() {
            let person = |state: &str| Kept { name: "maya".into(), value: state.into() };
            let ids = buddy_identities(vec![person(row[0].as_str().unwrap()), person(BLOCKED)]);
            assert_eq!(ids.first, [0]);
            assert_eq!(!ids.blocked.is_empty(), row[4]);
            assert_eq!(buddy_checked(row[1].as_str().unwrap()), row[5]);
            assert_eq!(buddy_apart(row[2].as_bool().unwrap(), row[3].as_bool().unwrap()), row[6]);
        }
    }

    #[test]
    fn profile_changes_and_images_are_not_announced_twice() {
        use crate::people::outside::{MyPictures, MyProfile, ProfilePart};
        let mut old: Option<MyProfile> = None;
        for row in updates().get("profiles").unwrap().list().unwrap() {
            let [u, n, index, count, p, at, changed] = row.list().unwrap() else { panic!() };
            let picture = p.str().unwrap();
            let pictures = (old.as_ref().and_then(|it| it.pictures.as_ref()).map(|it| it.picture.as_str()) != Some(picture)).then(|| MyPictures {
                picture: picture.into(),
                sharp: String::new(),
                banner: String::new(),
            });
            let next = MyProfile {
                username: u.str().unwrap().into(),
                name: n.str().unwrap().into(),
                bio: String::new(),
                status: String::new(),
                links: "{}".into(),
                cosmetics: "{}".into(),
                own: "[]".into(),
                pictures,
                parts: vec![ProfilePart { part: "words".into(), at: at.int().unwrap() }],
                device: index.int().unwrap() as u32,
                devices: count.int().unwrap() as u32,
            };
            assert_eq!(Some(crate::people::profile_changed(&mut old, next)), changed.bool());
            assert_eq!(old.as_ref().unwrap().pictures.as_ref().unwrap().picture, picture);
        }
    }

    #[test]
    fn a_slow_store_coalesces_bursts_without_losing_the_last_change() {
        use BuddySaveEvent::*;
        let mut state = BuddySaveState::Idle;
        let (mut latest, mut saved) = (String::new(), Vec::new());
        for row in updates().get("saves").unwrap().list().unwrap() {
            let [event, queued, writes] = row.list().unwrap() else { panic!() };
            let action = match event.str().unwrap() {
                "start" => Begin,
                "finish" => Finish,
                update => {
                    latest = update.to_owned();
                    Changed
                }
            };
            let step = buddy_save_step(state, action);
            assert_eq!(Some(step.schedule), queued.bool());
            if action == Begin && state == BuddySaveState::Waiting {
                saved.push(latest.clone());
            }
            state = step.state;
            if action == Finish && state == BuddySaveState::Waiting {
                state = buddy_save_step(state, Begin).state;
                saved.push(latest.clone());
            }
            assert_eq!(Json::from(saved.clone()), *writes);
        }
        assert_eq!(state, BuddySaveState::Idle);
    }

    #[test]
    fn desktop_introductions_match_the_active_name_and_current_friend() {
        let data = updates();
        for row in data.get("introductions").unwrap().list().unwrap() {
            let mut command = buddy_intro_command(&row.to_string(), Some("acct"), "maya", true).unwrap();
            if command.action == BuddyIntroAction::Ask {
                command.question = "  hello?  ".into();
                command.friends.insert(2, "a".into());
            }
            assert_eq!(buddy_intro_request(Some("acct"), "maya", command), row.to_string());
        }
        for row in data.get("available").unwrap().list().unwrap() {
            let [open, current, matched, available, peer] = row.list().unwrap() else { panic!() };
            let visible = buddy_intros_open(open.bool().unwrap(), "maya", current.str().unwrap());
            assert_eq!(Some(visible), available.bool());
            let intro =
                json!({"id":"q","at":1_i64,"role":"mutual","q":"hello?","friend":"c","name":"cee","username":"bob","match":matched.str().unwrap()});
            let items = if visible { vec![introduction(&intro).unwrap()] } else { vec![] };
            assert_eq!(buddy_waiting(2, items.clone()), if visible { 3 } else { 2 });
            let standing = vec![Kept { name: "bob".into(), value: "a".into() }];
            assert_eq!(buddy_intro_peer("q", items, standing).as_deref(), peer.str());
        }
    }

    #[test]
    fn paired_commands_keep_their_original_payloads_and_list_only_stamp() {
        use BuddyCommand::*;
        let records = Json::read(include_str!("../../vectors/people_commands_v1.json")).unwrap();
        for row in records.list().unwrap() {
            let [ask, log, answer] = row.list().unwrap() else { panic!() };
            let request = buddy_phone_read(&ask.to_string());
            let first = log.list().unwrap().first();
            match request.command {
                List => assert_eq!(first, Some(&json!(["stamp", request.stamp.clone()]))),
                Lookup => assert_eq!(first, Some(&json!(["lookup", request.username.as_str()]))),
                Block => assert_eq!(first, Some(&json!(["block", request.id.as_str(), request.username.as_str(), request.key.as_str()]))),
                Add => assert_eq!(first, Some(&json!(["add", request.username.as_str(), request.prefix.clone()]))),
                Activity => assert_eq!(first, Some(&json!(["ga", Json::read(&request.activity)]))),
                Unknown => assert!(first.is_none()),
                _ => assert_eq!(first.and_then(Json::str), ask.get_str("op")),
            }
            let cards = answer.get("list").unwrap().list().unwrap().iter().filter_map(BuddyCard::read).collect();
            let buddy = answer.get("buddy").and_then(BuddyCard::read);
            let reply = buddy_phone_answer(request.clone(), cards, answer.get_str("found"), buddy, r#"{"game":"one"}"#, r#"{"owner":"a"}"#);
            let mut actual = Json::read(&reply).unwrap().into_map();
            if request.command == List {
                actual.remove("stamp");
            }
            assert_eq!(Json::Map(actual), *answer);
            let read = buddy_desktop_read(&reply, None);
            assert!(read.changed);
            assert!(!buddy_desktop_read(&reply, read.snapshot.as_deref()).changed);
            assert_eq!(read.cards.unwrap().len(), 1);
            assert_eq!(read.introductions.is_some(), request.introductions);
        }
        let add = buddy_phone_request(Add, None, Some("sam"), Some("ab"), None, None);
        assert_eq!(add, r#"{"op":"add","u":"sam","kp":"ab"}"#);
        let empty = buddy_desktop_read(r#"{"same":1,"stamp":"abc"}"#, None);
        assert!(!empty.changed && empty.cards.is_none() && empty.stamp.as_deref() == Some("abc"));
    }

    #[test]
    fn the_desktop_requests_the_list_after_each_interval_until_it_closes() {
        let recorded = Json::read(include_str!("../../vectors/net_timers_v1.json")).unwrap();
        let mut device = crate::running::tests::Device::new([]);
        // The app obtains the initial list, then registers for renewals.
        let mut requests = vec![device.now];
        device.turn(|c| desktop_friends_poll(c, true));
        for at in [19_999, 20_000, 39_999, 40_000, 60_000, 61_000, 80_000, 101_000] {
            device.now = at;
            if device.turn(|c| desktop_friends_due(c, false)).is_some() {
                requests.push(at);
            }
            assert_eq!(device.turn(|c| desktop_friends_due(c, false)), None);
            if at == 61_000 {
                device.turn(|c| desktop_friends_poll(c, false));
            }
        }
        assert_eq!(Json::from(requests), *recorded.get("poll").unwrap());
    }

    #[test]
    fn previous_desktop_records_keep_their_fields_in_the_same_order() {
        let recorded = before();
        for pair in recorded.get("read").unwrap().list().unwrap() {
            let [input, output] = pair.list().unwrap() else { panic!() };
            let read = buddy_card(&input.to_string());
            assert_eq!(read.clone().map(|card| buddy_write(card, false)), (!output.is_null()).then(|| output.to_string()));
            if let Some(card) = read {
                let mut undated = output.clone().into_map();
                undated.remove("a");
                assert_eq!(buddy_write(card, true), Json::Map(undated).to_string());
            }
        }
        for pair in recorded.get("gone").unwrap().list().unwrap() {
            let [input, output] = pair.list().unwrap() else { panic!() };
            assert_eq!(buddies_gone(input.str().unwrap()), output.to_string());
        }
    }

    #[test]
    fn a_display_name_a_block_and_a_chat_have_independent_answers() {
        let recorded = before();
        let all = recorded.get("all").unwrap().list().unwrap();
        let ids = all.iter().map(|j| j.get_str("i").unwrap()).collect::<Vec<_>>();
        let index = buddy_index(
            all.iter()
                .map(|j| BuddyIndexEntry {
                    username: j.get_text("u").unwrap(),
                    state: j.get_text("s").unwrap(),
                    at: j.get("a").unwrap().int().unwrap(),
                    beyond: false,
                    was: vec![],
                })
                .collect(),
        );
        let id = |i: u32| ids[i as usize];
        assert_eq!(Json::from(index.shown.into_iter().map(id).collect::<Vec<_>>()), *recorded.get("shown").unwrap());
        assert_eq!(buddy_id_indices(vec!["a", "b", "a", "c"]), [0, 1, 3]);
        for lookup in recorded.get("lookups").unwrap().list().unwrap() {
            let [name, standing, blocked, via, no] = lookup.list().unwrap() else { panic!() };
            let n = name.str().unwrap();
            let find = |name: String| index.names.iter().find(|it| it.username == name);
            let under = find(tidy_username(n));
            let chat = buddy_address(n).and_then(find);
            assert_eq!(under.and_then(|it| it.standing).map(id), standing.str());
            assert_eq!(under.and_then(|it| it.blocked).map(id), blocked.str());
            assert_eq!(chat.and_then(|it| it.address).map(id), via.str());
            assert_eq!(chat.is_some_and(|it| it.blocked_address), no.bool().unwrap());
        }
        let share = buddy_directory_share("c", vec!["c", "b", "a", "a", "d", ""]);
        assert_eq!((share.index, share.of), (2, 4));
        let alone = buddy_directory_share("", vec!["a"]);
        assert_eq!((alone.index, alone.of), (0, 1));
    }

    #[test]
    fn paired_introductions_expose_only_the_previous_screen_fields() {
        let recorded = before();
        let [input, expected] = recorded.get("introduced").unwrap().list().unwrap() else { panic!() };
        let ask = r#"{"owner":"owner","mine":"maya","action":"ask","q":"What?","ids":["one",12]}"#;
        assert_eq!(buddy_intro_command(ask, Some("owner"), "maya", true).unwrap().friends, ["one"]);
        assert!(buddy_intro_command(ask, Some("wrong"), "maya", true).is_none());
        assert!(buddy_intro_command(ask, Some("owner"), "maya", false).is_none());
        let old = json!({"owner":"owner","mine":"maya","items":input.clone()});
        let read = buddy_introductions_read(&old.to_string()).unwrap();
        assert_eq!(buddy_introductions(&read.owner, &read.mine, read.items), expected.to_string());
        assert!(buddy_introductions_read("{}").is_none());
        assert_eq!(buddy_introducible("me", vec!["you", "someone", "me", "invalid+"], vec!["YOU"]), [1]);
    }

    #[test]
    fn the_phone_directory_and_groups_still_speak_the_same_format() {
        let recorded = before();
        let read = phone_group_draft(&recorded.get("draft").unwrap().to_string(), Some("a")).unwrap();
        assert!(read.members[0].admin && read.members[0].me);
        assert!(!read.members[1].admin && !read.members[1].me);
        assert_eq!(phone_group_save(read), recorded.get("saved").unwrap().to_string());
        for pair in recorded.get("digits").unwrap().list().unwrap() {
            let [input, output] = pair.list().unwrap() else { panic!() };
            assert_eq!(friends::friend_address_key(input.str().unwrap()), output.str().unwrap());
        }
        for pair in recorded.get("offers").unwrap().list().unwrap() {
            let [input, output] = pair.list().unwrap() else { panic!() };
            let i = input.int().unwrap();
            assert_eq!(friends::friend_offer(i & 1 != 0, if i & 2 != 0 { "asked" } else { "" }, i & 4 != 0, i & 8 != 0), output.bool().unwrap());
        }
        for pair in recorded.get("hello").unwrap().list().unwrap() {
            let [input, output] = pair.list().unwrap() else { panic!() };
            assert_eq!(friends::friends_probe(input.str()), output.bool().unwrap());
        }
        for pair in recorded.get("internet").unwrap().list().unwrap() {
            let [input, output] = pair.list().unwrap() else { panic!() };
            let i = input.int().unwrap();
            let route = friends::FriendRoute { up: i & 1 != 0, metered: i & 2 != 0, linked: None };
            assert_eq!(friends::friends_online(true, vec![route]), output.bool().unwrap());
        }
    }
    #[test]
    fn a_computer_gets_the_same_list_and_identity_fields_as_before() {
        let recorded = Json::read(include_str!("../../vectors/relay_handover_v1.json")).unwrap();
        let old = before();
        let rows: Vec<_> = old.get("all").unwrap().list().unwrap().iter().take(3).cloned().rev().collect();
        let list = Json::List(rows.clone()).to_string();
        let cards = rows.iter().map(|r| BuddyCard::read(r).unwrap()).collect::<Vec<_>>();
        let mark = for_stamp(cards.clone());
        let stamp = crate::pair::texts::stamp(&mark);
        for entry in recorded.get("handover").unwrap().list().unwrap() {
            let [signed, keys, what, joined, linked, mark_input, expected] = entry.list().unwrap() else { panic!() };
            let (signed, keys) = (signed.bool().unwrap(), keys.bool().unwrap());
            let id = signed.then_some("phone");
            let ask = buddy_handover_read(&what.to_string(), id);
            assert_eq!(ask.device.as_deref(), linked.str());
            let joined_here = ask.buddies.map(|b| json!([b, Json::read(&ask.gone).unwrap()])).unwrap_or_default();
            assert_eq!(joined_here, *joined);
            if !ask.whole {
                assert_eq!(mark, *mark_input);
            }
            let owner = BuddyOwner {
                address: signed.then(|| "a@test".into()),
                account_name: "sam".into(),
                mine: keys.then(|| vec![254, 1]),
                lists: if keys { "list".into() } else { String::new() },
                username: "sam".into(),
                name: "Sam".into(),
                bio: "💡".into(),
                id: id.map(Into::into),
            };
            // The capture holds the exact undated input. The existing pairing stamp has its own replay suite.
            let have = ask.have.as_deref().map(|s| if s == "fixed" { stamp.as_str() } else { s });
            let scalar = ask.whole.then_some(&[0, 14, 255][..]);
            let chats = (keys && ask.whole).then_some(br#"{"threads":[]}"#.as_slice());
            let reply = buddy_handover_answer(owner, cards.clone(), have, &list, r#"{"lost":4}"#, scalar, chats).unwrap();
            let expected = if ask.whole { expected.clone() } else { expected.clone().and("stamp", Some(stamp.as_str())) };
            assert_eq!(reply, expected.to_string());
        }
    }
}
