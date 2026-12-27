//! Introductions: someone asks a friend whether they know anybody for a question, the friend offers to introduce another,
//! and both of those say yes to each other through them. Until both have, neither is told who the other is: each hears a
//! tag, which only an account's own name makes again. What each says yes to is signed.
use super::friend::{BLOCKED, Friend, THEIRS, YES};
use super::list::{Place, put};
use super::outside::{Way, friend_did, say, sign};
use super::requests::{is_key_of, look_up};
use super::{Did, No, People, listed, name_watch, numbers, under, write_numbers};
use crate::crypto::{name_of, random, sha256, signed_by};
use crate::files::hex;
use crate::files::is_hex;
use crate::json;
use crate::json::{Json, Map};
use crate::money::spending::is_reached_free;
use crate::running::Core;
use crate::signed::{is_username, tidy_username};
use crate::text::{base64, units};
use crate::time::{DAY, MINUTE};
use crate::{names, wire};

pub const KIND: &str = "intro-v1";
/// How long one lasts, and how far ahead of this clock one may be made.
pub(super) const LASTS: i64 = 7 * DAY;
const AHEAD: i64 = 5 * MINUTE;
/// How long it counts that the directory gave a name to a key.
const FRESH: i64 = 3 * MINUTE;
const RETRY: i64 = 5 * MINUTE;
pub(super) const QUESTION: usize = 200;
pub(super) const NOTE: usize = 120;
/// The most friends one question goes to, that are held at once, that one friend has open, and that are over but still
/// remembered.
pub(super) const FRIENDS: usize = 8;
const ITEMS: usize = 64;
const OF_ONE: usize = 8;
const CLOSED: usize = 512;

names! {
    /// Which of the three this account is in an introduction.
    pub enum IntroRole {
        /// Who asked.
        Asker,
        /// The friend of both.
        Mutual,
        /// Whom the friend thought of.
        Guest,
    }
}
wire! {
    pub struct IntroRow {
        pub id: String,
        pub at: i64,
        pub role: IntroRole,
        pub question: String,
        /// The friend it came from or went to, and their username.
        pub friend: String,
        pub friend_name: String,
        /// Empty while nobody was offered.
        pub note: String,
        /// Whom this person offered.
        pub candidate_name: String,
        /// This person said yes; and all of them have.
        pub approved: bool,
        pub connected: bool,
        /// Whom it led to. `peer` is their account, where a message can be written to them.
        pub username: String,
        pub peer: String,
    }
    pub struct Introductions {
        /// Whether there can be any now.
        pub open: bool,
        pub items: Vec<IntroRow>,
    }
}

#[allow(clippy::derivable_impls)] // the macro that makes it derives none
impl Default for IntroRole {
    fn default() -> Self {
        Self::Asker
    }
}

#[derive(Clone, Default)]
struct Intro {
    id: String,
    at: i64,
    role: IntroRole,
    question: String,
    friend: String,
    friend_name: String,
    /// This account's username when it was made. Under another name it is over.
    mine: String,
    note: String,
    candidate: String,
    candidate_name: String,
    /// What stands for the other, whom this account is not told of.
    tag: String,
    approved: bool,
    connected: bool,
    username: String,
    matched: String,
    /// The one who asked agrees that the other is told of it; and the other has it.
    may_forward: bool,
    received: bool,
    /// Who said yes, with their signature of it.
    signatures: Vec<(String, String)>,
    /// Who heard that all is well.
    delivered: Vec<String>,
    /// The last time the two were told of each other, who was ready, and when that was.
    round: String,
    ready: Vec<String>,
    checked: i64,
    verified: Option<Friend>,
    checking: bool,
    retry_after: i64,
    attempts: u32,
}

#[derive(Default)]
pub struct Intros {
    items: Vec<Intro>,
    /// Those that are over, by who and which, and until when that is remembered; and who is still to be told so.
    closed: Vec<(String, i64)>,
    stops: Vec<(String, i64)>,
}

fn tag(request: &str, id: &str) -> String {
    hex(&sha256(format!("uplink-intro-v1/{request}/{id}").as_bytes())[..16])
}

/// Whether a text can be shown as someone's own words: not empty, not too long, no gaps around it, and nothing in it that
/// turns the text about it.
fn is_text(text: &str, most: usize) -> bool {
    let bad = |c: char| matches!(c, '\0'..='\u{1f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}');
    !text.is_empty() && units::length(text) <= most && units::trim(text) == text && !text.contains(bad)
}

fn is_name(username: &str) -> bool {
    is_username(username) && tidy_username(username) == username
}

fn is_fresh(at: i64, now: i64) -> bool {
    at > 0 && now >= at - AHEAD && now < at.saturating_add(LASTS)
}

impl Intro {
    fn new(id: String, at: i64, role: IntroRole, question: &str, friend: &Friend, mine: &str) -> Self {
        Self {
            id,
            at,
            role,
            question: question.into(),
            friend: friend.id.clone(),
            friend_name: friend.username.clone(),
            mine: mine.into(),
            ..Self::default()
        }
    }

    fn read(kept: &Json) -> Option<Self> {
        let text = |name: &str| kept.get_str(name).unwrap_or_default().to_owned();
        let yes = |name: &str| kept.get(name) == Some(&Json::Bool(true));
        let friend = Friend { id: kept.get("friend")?.str()?.into(), username: kept.get("name")?.str()?.into(), ..Friend::default() };
        let role = IntroRole::named(kept.get("role")?.str()?)?;
        let new = Self::new(kept.get("id")?.str()?.into(), kept.get("at")?.int()?, role, kept.get("q")?.str()?, &friend, kept.get("mine")?.str()?);
        let signatures = under(kept, "signatures");
        Some(Self {
            note: text("note"),
            candidate: text("candidate"),
            candidate_name: text("candidateName"),
            tag: text("tag"),
            approved: yes("approved"),
            connected: yes("connected"),
            username: text("username"),
            matched: text("match"),
            may_forward: yes("forward"),
            received: yes("received"),
            signatures: signatures.iter().filter_map(|(id, it)| Some((id.clone(), it.str()?.into()))).collect(),
            delivered: listed(kept, "delivered").iter().filter_map(|it| it.str().map(Into::into)).collect(),
            round: text("round"),
            checked: kept.get("checked").and_then(Json::int).unwrap_or(0),
            verified: kept.get("verified").and_then(Friend::read),
            ..new
        })
    }

    fn write(&self) -> Json {
        let role = format!("{:?}", self.role).to_ascii_lowercase();
        let mut all = Map::default();
        for (name, text) in
            [("id", &self.id), ("role", &role), ("q", &self.question), ("friend", &self.friend), ("name", &self.friend_name), ("mine", &self.mine)]
        {
            all.set(name, &**text);
        }
        for (name, text) in [("note", &self.note), ("candidateName", &self.candidate_name), ("username", &self.username), ("match", &self.matched)] {
            if !text.is_empty() {
                all.set(name, &**text);
            }
        }
        for (name, yes) in [("approved", self.approved), ("connected", self.connected), ("forward", self.may_forward), ("received", self.received)] {
            all.set(name, yes);
        }
        for (name, text) in [("candidate", &self.candidate), ("tag", &self.tag), ("round", &self.round)] {
            all.set(name, &**text);
        }
        all.set("at", self.at);
        all.set("checked", self.checked);
        all.set("signatures", Map(self.signatures.iter().map(|(id, it)| (id.clone(), it.clone().into())).collect()));
        all.set("delivered", self.delivered.clone());
        if let Some(verified) = &self.verified {
            all.set("verified", verified.line());
        }
        all.into()
    }

    fn is_mutual(&self) -> bool {
        self.role == IntroRole::Mutual
    }

    fn is_offered(&self) -> bool {
        !self.note.is_empty()
    }

    fn signed(&self, id: &str) -> Option<&str> {
        self.signatures.iter().find(|(by, _)| by == id).map(|(_, it)| &**it)
    }

    fn is_recent(&self, now: i64) -> bool {
        self.checked > 0 && (now - self.checked).abs() < FRESH
    }
}

impl Intros {
    pub fn read(kept: &str, now: i64) -> Self {
        let kept = Json::read(kept).unwrap_or(Json::Null);
        let times = |name: &str| numbers(under(&kept, name)).collect();
        let items = listed(&kept, "items").iter().take(ITEMS);
        Self { items: items.filter_map(Intro::read).filter(|it| is_fresh(it.at, now)).collect(), closed: times("closed"), stops: times("stops") }
    }

    fn write(&self) -> String {
        let times = |all: &[(String, i64)]| write_numbers(all.iter().map(|(which, until)| (which, until)));
        json!({
            "items": self.items.iter().map(Intro::write).collect::<Vec<_>>(), "closed": times(&self.closed), "stops": times(&self.stops),
        })
        .to_string()
    }

    fn get(&self, id: &str) -> Option<&Intro> {
        self.items.iter().find(|it| it.id == id)
    }

    /// Remembers one that is over, in place of the oldest where there is no more room.
    fn close(&mut self, which: String, until: i64) {
        self.closed.push((which, until));
        if self.closed.len() > CLOSED {
            self.closed.remove(0);
        }
    }
}

impl People {
    /// Whether this account can introduce, and be introduced: it is known by one name, and nothing is wrong with that.
    fn may_introduce(&self) -> bool {
        self.ready && !self.nobodys && !self.is_retired(&self.me.id) && is_name(self.my_name()) && self.own_change().is_none()
    }

    /// Whether someone is a friend who is surely who they say.
    fn is_sure(&self, held: &super::list::Held) -> bool {
        let it = &held.friend;
        let known = it.is(YES) && it.id != self.me.id && !self.is_retired(&it.id) && held.place != Place::Beyond;
        known && is_name(&it.username) && it.username != self.my_name() && !self.is_name_changed(&it.id) && is_key_of(&it.key, &it.id)
    }

    /// The friend `id`, where they are surely that, still called `name` if one is given, and nobody blocked has their name.
    fn sure(&self, id: &str, name: Option<&str>) -> Option<&Friend> {
        let held = self.held(id).filter(|it| self.is_sure(it) && name.is_none_or(|name| it.friend.username == name))?;
        let blocked = |it: &super::list::Held| it.friend.is(BLOCKED) && it.friend.username.to_lowercase() == held.friend.username;
        (!self.all.iter().any(blocked)).then_some(&held.friend)
    }

    /// Whom something can be asked of, or who can be offered.
    pub fn to_introduce(&self) -> Vec<String> {
        if !self.may_introduce() {
            return Vec::new();
        }
        self.shown().into_iter().filter_map(|it| self.sure(&it.id, None)).map(|it| it.id.clone()).collect()
    }

    pub fn introductions(&self) -> Introductions {
        let open = self.may_introduce();
        let shown = |it: &&Intro| self.minute < it.at + LASTS && it.mine == self.my_name() && !(it.connected && it.is_mutual());
        let items = self.intros.items.iter().rev().filter(|_| open).filter(shown).map(|it| self.intro_row(it)).collect();
        Introductions { open, items }
    }

    fn intro_row(&self, it: &Intro) -> IntroRow {
        let peer = self.standing(&it.username).filter(|peer| it.connected && !it.is_mutual() && peer.id == it.matched);
        let peer = peer.and_then(|peer| self.sure(&peer.id, Some(&it.username)));
        IntroRow {
            id: it.id.clone(),
            at: it.at,
            role: it.role,
            question: it.question.clone(),
            friend: it.friend.clone(),
            friend_name: it.friend_name.clone(),
            note: it.note.clone(),
            candidate_name: it.candidate_name.clone(),
            approved: it.approved,
            connected: it.connected,
            username: if it.connected { it.username.clone() } else { String::new() },
            peer: peer.map(|peer| peer.id.clone()).unwrap_or_default(),
        }
    }

    /// Whether what stands for the other in `it` stands for someone who is known here: then they need no introduction.
    fn is_known(&self, it: &Intro) -> bool {
        let is = |id: &String| tag(&it.id, id) == it.tag;
        !it.tag.is_empty() && (is(&self.me.id) || is(&it.friend) || self.all.iter().any(|held| is(&held.friend.id) || held.friend.was.iter().any(is)))
    }

    /// Whether somebody here has the account or the name of the one to be met.
    fn is_taken(&self, peer: &Friend) -> bool {
        let same = |it: &Friend| it.id == peer.id || it.was.contains(&peer.id) || tidy_username(&it.username) == peer.username;
        peer.username == self.my_name() || self.is_retired(&peer.id) || self.all.iter().any(|it| same(&it.friend))
    }

    fn is_valid(&self, it: &Intro, now: i64) -> bool {
        if !self.may_introduce() || it.mine != self.my_name() || !is_fresh(it.at, now) {
            return false;
        }
        if it.connected && !it.is_mutual() {
            let Some(peer) = &it.verified else { return false };
            return self.sure(&peer.id, Some(&peer.username)).is_some() && self.standing(&peer.username).is_some_and(|stands| stands.id == peer.id);
        }
        if self.sure(&it.friend, Some(&it.friend_name)).is_none() {
            return false;
        }
        if it.is_mutual() {
            return !it.is_offered() || self.sure(&it.candidate, Some(&it.candidate_name)).is_some();
        }
        !self.is_known(it) && it.verified.as_ref().is_none_or(|peer| !self.is_taken(peer))
    }

    /// One that is still going on.
    fn intro(&self, id: &str, now: i64) -> Option<&Intro> {
        self.intros.get(id).filter(|it| self.is_valid(it, now))
    }

    /// The words someone says yes to: what was asked, what was said of them, by whom, and what stands for the other.
    fn consent(&self, it: &Intro, by: &str, name: &str) -> Vec<u8> {
        let me = &*self.me.id;
        let asking = if it.is_mutual() { by == it.friend } else { (it.role == IntroRole::Asker) == (by == me) };
        let other = match it.is_mutual() {
            true => tag(&it.id, if asking { &it.candidate } else { &it.friend }),
            false if by == me => it.tag.clone(),
            false => tag(&it.id, me),
        };
        let mutual = if it.is_mutual() { me } else { &it.friend };
        json!([KIND, &*it.id, it.at, &*it.question, &*it.note, mutual, asking, by, name, other]).to_string().into()
    }

    fn agrees(&self, it: &Intro, by: &Friend, signature: Option<&str>) -> bool {
        let signature = signature.filter(|it| it.len() == 88).and_then(base64::exactly::<64>);
        let key = base64::decode(&by.key);
        key.zip(signature).is_some_and(|(key, signature)| signed_by(&by.id, &key, &self.consent(it, &by.id, &by.username), &signature))
    }
}

/// The same item, to be changed. It is kept by whoever changes it.
fn change(core: &mut Core, id: &str, how: impl FnOnce(&mut Intro)) {
    if let Some(it) = core.people.intros.items.iter_mut().find(|it| it.id == id) {
        how(it);
        keep(core);
    }
}

fn keep(core: &mut Core) {
    let kept = core.people.intros.write();
    core.keep(&format!("introductions:{}", core.people.me.id), kept);
}

/// Lets go of those that run out, or that somebody in them is no friend for any more.
pub fn tidy(core: &mut Core) {
    let now = core.now;
    if core.people.mine.is_none() {
        return;
    }
    let intros = &core.people.intros;
    if intros.closed.iter().chain(&intros.stops).any(|(_, until)| *until <= now) {
        let intros = &mut core.people.intros;
        intros.closed.retain(|(_, until)| *until > now);
        intros.stops.retain(|(_, until)| *until > now);
        keep(core);
    }
    let over = core.people.intros.items.iter().filter(|it| !core.people.is_valid(it, now)).map(|it| it.id.clone());
    for id in over.collect::<Vec<_>>() {
        end(core, &id, None);
    }
}

/// Sends a word of an introduction. A phone is woken only for the first of those that have something for a person to read.
fn send(core: &mut Core, to: &str, word: &str, it: &Intro, more: Json) {
    if core.people.sure(to, None).is_none() {
        return;
    }
    let mut body = json!({"op": word, "id": &*it.id, "at": it.at});
    if let (Json::Map(body), Json::Map(more)) = (&mut body, more) {
        body.0.extend(more.0);
    }
    let first = matches!(word, "ask" | "offer" | "invite") && it.attempts == 1;
    say(core, to, KIND, body, if first { Way::Sealed } else { Way::Quiet }, |_, _| {});
}

/// One is over: the others are told, but for the one who said so.
fn end(core: &mut Core, id: &str, from: Option<&str>) {
    let intros = &mut core.people.intros;
    let Some(at) = intros.items.iter().position(|it| it.id == id) else { return };
    let it = intros.items.remove(at);
    if is_fresh(it.at, core.now) {
        for to in [Some(&it.friend), Some(&it.candidate).filter(|_| it.may_forward)].into_iter().flatten() {
            let which = format!("{to}/{id}");
            let until = it.at + LASTS;
            core.people.intros.close(which.clone(), until);
            if !it.connected && Some(&**to) != from && core.people.sure(to, None).is_some() {
                core.people.intros.stops.push((which, until));
            }
        }
    }
    keep(core);
    tell_stops(core);
}

/// Says that one is over to those who have not heard it.
fn tell_stops(core: &mut Core) {
    for (which, until) in core.people.intros.stops.clone() {
        let to = which.split('/').next().unwrap_or_default().to_owned();
        let id = which.split('/').next_back().unwrap_or_default();
        let body = json!({"op": "stop", "id": id, "at": until - LASTS});
        let heard = move |core: &mut Core| {
            core.people.intros.stops.retain(|(had, _)| *had != which);
            keep(core);
        };
        if core.people.sure(&to, None).is_none() {
            heard(core);
            continue;
        }
        say(core, &to, KIND, body, Way::Quiet, move |core, went| {
            if went.sent {
                heard(core);
            }
        });
    }
}

pub(super) fn recipients(friends: Vec<String>) -> Vec<String> {
    let mut seen = std::collections::HashSet::new();
    friends.into_iter().filter(|id| seen.insert(id.clone())).collect()
}

/// Puts a question to friends: whether they know somebody for it.
pub fn ask(core: &mut Core, number: u32, question: &str, friends: Vec<String>) {
    let (now, question) = (core.now, units::trim(question).to_owned());
    let friends = recipients(friends);
    if !is_text(&question, QUESTION) || !(1..=FRIENDS).contains(&friends.len()) {
        return friend_did(core, number, Did::no(No::Question));
    }
    tidy(core);
    let people = &core.people;
    let full = people.intros.items.len() + friends.len() > ITEMS;
    if !people.may_introduce() || full || friends.iter().any(|id| people.sure(id, None).is_none()) {
        return friend_did(core, number, Did::no(No::Gone));
    }
    for id in &friends {
        let asked = |it: &Intro| it.role == IntroRole::Asker && it.question == question && it.friend == *id && !it.connected;
        if core.people.intros.items.iter().any(asked) {
            continue;
        }
        let Some(friend) = core.people.get(id) else { continue };
        let new = Intro::new(hex(&random::<16>()), now, IntroRole::Asker, &question, friend, core.people.my_name());
        let which = new.id.clone();
        core.people.intros.items.push(new);
        keep(core);
        go_on(core, &which, false);
    }
    friend_did(core, number, Did::of(""));
}

/// Offers a friend for somebody's question, with a word about them.
pub fn offer(core: &mut Core, number: u32, id: &str, candidate: &str, note: &str) {
    let (now, note) = (core.now, units::trim(note).to_owned());
    let people = &core.people;
    let it = people.intro(id, now).filter(|it| it.is_mutual());
    let person = people.sure(candidate, None).filter(|person| it.is_some_and(|it| it.friend != person.id && it.friend_name != person.username));
    let (Some(it), Some(name)) = (it, person.map(|it| it.username.clone())) else { return friend_did(core, number, Did::no(No::Gone)) };
    if !is_text(&note, NOTE) {
        return friend_did(core, number, Did::no(No::Gone));
    }
    if !it.is_offered() {
        change(core, id, |it| (it.candidate, it.candidate_name, it.note) = (candidate.into(), name, note));
        go_on(core, id, false);
    }
    friend_did(core, number, Did::of(""));
}

/// Says yes to being introduced, signed, where the person takes messages from people who are no friends yet.
pub fn accept(core: &mut Core, number: u32, id: &str) {
    let now = core.now;
    let Some(it) = core.people.intro(id, now).filter(|it| !it.is_mutual() && it.is_offered()) else {
        return friend_did(core, number, Did::no(No::Gone));
    };
    if it.approved {
        return friend_did(core, number, Did::of(""));
    }
    let id = id.to_owned();
    is_reached_free(core, &core.people.me.id.clone(), move |core, is_free| {
        if is_free != Some(true) {
            return friend_did(core, number, Did::no(No::Settings));
        }
        let people = &core.people;
        let Some(it) = people.intro(&id, core.now) else { return friend_did(core, number, Did::no(No::Gone)) };
        let (me, words) = (people.me.id.clone(), people.consent(it, &people.me.id, people.my_name()));
        sign(core, &me.clone(), &words, move |core, signature| {
            let Some(signature) = signature.filter(|it| it.len() == 64) else { return friend_did(core, number, Did::no(No::NotSigned)) };
            if core.people.intro(&id, core.now).is_none() {
                return friend_did(core, number, Did::no(No::Gone));
            }
            change(core, &id, |it| {
                it.approved = true;
                it.signatures = vec![(me, base64::encode(&signature))];
            });
            go_on(core, &id, false);
            friend_did(core, number, Did::of(""));
        });
    });
}

pub fn close(core: &mut Core, id: &str) {
    end(core, id, None);
}

/// Says what is next to be said in one, and when it is said again if nothing comes of it.
fn go_on(core: &mut Core, id: &str, again: bool) {
    let now = core.now;
    if core.people.intro(id, now).is_none() {
        return;
    }
    let Some(it) = core.people.intros.items.iter_mut().find(|it| it.id == id) else { return };
    if !again {
        it.attempts = 0;
    }
    it.retry_after = now + (RETRY << it.attempts.min(6));
    it.attempts += 1;
    if it.is_mutual() && it.signatures.len() > 1 && !it.connected && !it.is_recent(now) {
        it.round = hex(&random::<16>());
        it.checked = now;
        it.ready.clear();
        keep(core);
    }
    let Some(it) = core.people.intros.get(id).cloned() else { return };
    if it.is_mutual() {
        return go_between(core, &it);
    }
    if it.connected {
        send(core, &it.friend, "done", &it, json!({"round": &*it.round}));
    } else if it.approved {
        let signature = it.signed(&core.people.me.id).unwrap_or_default().to_owned();
        send(core, &it.friend, "yes", &it, json!({"sig": signature}));
    } else if !it.is_offered() {
        send(core, &it.friend, "ask", &it, json!({"q": &*it.question}));
    }
}

/// What the friend of both says next.
fn go_between(core: &mut Core, it: &Intro) {
    if !it.is_offered() {
        return;
    }
    if !it.may_forward {
        return send(core, &it.friend, "propose", it, json!({"tag": tag(&it.id, &it.candidate)}));
    }
    if it.signatures.len() < 2 {
        let (to, other, word) = if it.received { (&it.friend, &it.candidate, "offer") } else { (&it.candidate, &it.friend, "invite") };
        if it.signed(to).is_none() {
            send(core, to, word, it, json!({"q": &*it.question, "note": &*it.note, "tag": tag(&it.id, other)}));
        }
        return;
    }
    for (to, other) in [(&it.friend, &it.candidate), (&it.candidate, &it.friend)] {
        if it.delivered.contains(to) {
            continue;
        }
        if it.connected {
            send(core, to, "open", it, json!({"round": &*it.round}));
        } else if let (Some(other), Some(signature)) = (core.people.get(other), it.signed(other)) {
            let told = json!({"round": &*it.round, "key": &*other.key, "name": &*other.username, "sig": signature});
            send(core, to, "check", it, told);
        }
    }
}

/// Says again what nobody answered.
pub fn retry(core: &mut Core) {
    if !core.people.may_introduce() {
        return;
    }
    tidy(core);
    tell_stops(core);
    let now = core.now;
    let due = core.people.intros.items.iter().filter(|it| it.retry_after <= now && (!it.connected || it.is_mutual()));
    for id in due.map(|it| it.id.clone()).collect::<Vec<_>>() {
        go_on(core, &id, true);
    }
}

/// A friend said something in an introduction.
pub fn heard(core: &mut Core, from: &str, body: &Json) {
    let now = core.now;
    let text = |name: &str| body.get_str(name).unwrap_or_default();
    let (id, word, at) = (text("id"), text("op"), body.get("at").and_then(Json::int).unwrap_or(0));
    let which = format!("{from}/{id}");
    let people = &core.people;
    let over = || people.intros.closed.iter().any(|(had, _)| *had == which);
    if !people.may_introduce() || !is_hex(id, 32) || !is_fresh(at, now) || people.sure(from, None).is_none() || over() {
        return;
    }
    let Some(it) = people.intros.get(id) else { return heard_new(core, from, word, id, at, body) };
    if it.at != at || !people.is_valid(it, now) || (from != it.friend && from != it.candidate) {
        return;
    }
    let it = it.clone();
    match word {
        "stop" if !it.connected => end(core, id, Some(from)),
        "invite" if it.role == IntroRole::Guest && !it.connected => send(core, from, "received", &it, Json::Null),
        _ if it.is_mutual() => heard_between(core, it, from, word, body),
        "propose" if it.role == IntroRole::Asker && !it.is_offered() => {
            let tag = text("tag");
            if !is_hex(tag, 32) || (!it.tag.is_empty() && it.tag != tag) {
                return;
            }
            let it = Intro { tag: tag.into(), ..it };
            if core.people.is_known(&it) {
                return end(core, id, None);
            }
            change(core, id, |had| had.tag = tag.into());
            send(core, from, "forward", &it, json!({"tag": tag}));
        }
        "offer" if it.role == IntroRole::Asker && !it.is_offered() && it.tag == text("tag") => {
            if let Some((note, _)) = offered(&it.question, body) {
                change(core, id, |it| it.note = note);
            }
        }
        "check" if it.approved && !it.connected && !it.checking => check(core, it, body),
        "open" if it.approved && it.verified.is_some() && is_hex(text("round"), 32) && it.round == text("round") => connect(core, it),
        _ => {}
    }
}

/// What a friend says of the other, and what stands for them.
fn offered(question: &str, body: &Json) -> Option<(String, String)> {
    let text = |name: &str| body.get(name).and_then(Json::str);
    let (note, tag) = (text("note").filter(|it| is_text(it, NOTE))?, text("tag").filter(|it| is_hex(it, 32))?);
    (text("q") == Some(question)).then(|| (note.into(), tag.into()))
}

fn heard_new(core: &mut Core, from: &str, word: &str, id: &str, at: i64, body: &Json) {
    let now = core.now;
    let (which, intros) = (format!("{from}/{id}"), &core.people.intros);
    let shut = |core: &mut Core| {
        core.people.intros.close(which, at + LASTS);
        keep(core);
    };
    if word == "stop" {
        return shut(core);
    }
    let question = body.get("q").and_then(Json::str).filter(|it| is_text(it, QUESTION));
    let full = intros.items.len() >= ITEMS || intros.items.iter().filter(|it| it.friend == from && !it.connected).count() >= OF_ONE;
    let role = match word {
        "ask" => IntroRole::Mutual,
        "invite" => IntroRole::Guest,
        _ => return,
    };
    let (Some(question), Some(friend), false) = (question, core.people.get(from), full) else { return };
    let mut new = Intro::new(id.into(), at, role, question, friend, core.people.my_name());
    if role == IntroRole::Guest {
        let Some((note, tag)) = offered(question, body) else { return };
        (new.note, new.tag) = (note, tag);
    }
    if !core.people.is_valid(&new, now) {
        return shut(core);
    }
    core.people.intros.items.push(new.clone());
    keep(core);
    if role == IntroRole::Guest {
        send(core, from, "received", &new, Json::Null);
    }
}

/// One of the two said something to the friend of both.
fn heard_between(core: &mut Core, it: Intro, from: &str, word: &str, body: &Json) {
    let now = core.now;
    let text = |name: &str| body.get(name).and_then(Json::str);
    let round = !it.round.is_empty() && text("round") == Some(&*it.round);
    if !it.is_offered() || (!it.may_forward && word != "forward") {
        return;
    }
    match word {
        "forward" if !it.may_forward && from == it.friend && text("tag") == Some(&*tag(&it.id, &it.candidate)) => {
            change(core, &it.id, |it| it.may_forward = true);
            go_on(core, &it.id, false);
        }
        "received" if from == it.candidate && !it.received => {
            change(core, &it.id, |it| it.received = true);
            go_on(core, &it.id, false);
        }
        "yes" if !it.connected && it.signed(from).is_none() => {
            let signature = text("sig").unwrap_or_default().to_owned();
            if core.people.get(from).is_none_or(|friend| !core.people.agrees(&it, friend, Some(&signature))) {
                return;
            }
            let first = from == it.candidate && !it.received;
            change(core, &it.id, |it| {
                it.received |= first;
                it.signatures.push((from.into(), signature));
            });
            if first || !it.signatures.is_empty() {
                go_on(core, &it.id, false);
            }
        }
        "ready" if round && !it.connected && it.is_recent(now) && it.signatures.len() == 2 && !it.ready.iter().any(|id| id == from) => {
            let both = !it.ready.is_empty();
            change(core, &it.id, |it| {
                it.ready.push(from.into());
                it.connected = both;
            });
            if both {
                go_on(core, &it.id, false);
            }
        }
        "done" if round && it.connected && !it.delivered.iter().any(|id| id == from) => {
            if it.delivered.is_empty() {
                change(core, &it.id, |it| it.delivered.push(from.into()));
            } else {
                end(core, &it.id, None);
            }
        }
        _ => {}
    }
}

/// What came of asking the directory for the one to be met.
#[derive(PartialEq)]
enum Asked {
    Theirs,
    /// The name leads to somebody else, or this person takes no messages from people who are no friends yet.
    No,
    NotNow,
}

/// Whether the directory gives the name of `peer` to `peer`, and the person may be introduced.
fn ask_directory(core: &mut Core, peer: &Friend, then: impl FnOnce(&mut Core, Asked) + Send + 'static) {
    let now = core.now;
    if !core.people.names.lookups.take(now) {
        return then(core, Asked::NotNow);
    }
    let (id, key) = (peer.id.clone(), peer.key.clone());
    look_up(core, &peer.username.clone(), "", false, move |core, found| match found.filter(|it| it.trouble.is_empty() && !it.too_many) {
        None => then(core, Asked::NotNow),
        Some(found) if found.who.as_ref().is_some_and(|who| who.id == id && who.key == key) => ask_settings(core, then),
        Some(_) => then(core, Asked::No),
    });
}

fn ask_settings(core: &mut Core, then: impl FnOnce(&mut Core, Asked) + Send + 'static) {
    is_reached_free(core, &core.people.me.id.clone(), |core, is_free| {
        let said = match is_free {
            Some(true) => Asked::Theirs,
            Some(false) => Asked::No,
            None => Asked::NotNow,
        };
        then(core, said);
    });
}

/// The friend of both told who the other is, with their signed yes. That is looked up before this account is ready.
fn check(core: &mut Core, it: Intro, body: &Json) {
    let text = |name: &str| body.get_str(name).unwrap_or_default();
    let (key, name, round) = (text("key"), text("name"), text("round").to_owned());
    let Some(id) = base64::exactly::<33>(key).and_then(|key| name_of(&key)) else { return };
    let peer = Friend { id, key: key.into(), username: name.into(), at: core.now, check: THEIRS.into(), state: YES.into(), ..Friend::default() };
    let agrees = is_name(name) && is_hex(&round, 32) && tag(&it.id, &peer.id) == it.tag && core.people.agrees(&it, &peer, Some(text("sig")));
    if !agrees {
        return;
    }
    if core.people.is_taken(&peer) {
        return end(core, &it.id, None);
    }
    change(core, &it.id, |it| it.checking = true);
    ask_directory(core, &peer.clone(), move |core, said| {
        let now = core.now;
        change(core, &it.id, |it| it.checking = false);
        match said {
            Asked::No => end(core, &it.id, None),
            Asked::Theirs if core.people.intro(&it.id, now).is_some_and(|it| !it.connected) && !core.people.is_taken(&peer) => {
                change(core, &it.id, |it| (it.verified, it.round, it.checked) = (Some(peer), round.clone(), now));
                send(core, &it.friend, "ready", &it, json!({"round": round}));
            }
            _ => {}
        }
    });
}

/// Both are ready: the other becomes a friend.
fn connect(core: &mut Core, it: Intro) {
    if it.connected {
        return go_on(core, &it.id, false);
    }
    let Some(peer) = it.verified.clone().filter(|_| !it.checking) else { return };
    change(core, &it.id, |it| it.checking = true);
    let (recent, id, met) = (it.is_recent(core.now), it.id, peer.clone());
    let then = move |core: &mut Core, said: Asked| {
        change(core, &id, |it| it.checking = false);
        if said == Asked::No {
            return end(core, &id, None);
        }
        if said == Asked::NotNow || core.people.intro(&id, core.now).is_none() || core.people.is_taken(&met) {
            return;
        }
        change(core, &id, |it| (it.connected, it.username, it.matched) = (true, met.username.clone(), met.id.clone()));
        let friend = met.id.clone();
        put(core, met);
        name_watch::confirmed(core, &friend);
        go_on(core, &id, false);
    };
    if recent { ask_settings(core, then) } else { ask_directory(core, &peer, then) }
}

/// Lets go of all of them, with the account.
pub fn forget(core: &mut Core) {
    core.people.intros = Intros::default();
    core.keep(&format!("introductions:{}", core.people.me.id), String::new());
}
