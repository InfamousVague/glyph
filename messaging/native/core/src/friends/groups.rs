//! Groups of friends. One is a name, members and admins, held on each member's phone and changed by an admin alone. What is
//! written in it goes to each member, sealed for them; two members need not be friends.
//!
//! It is told in envelopes of kind `group`: `state`, the whole group as it is now, from an admin, with a count that goes up
//! by one with each change; `text`; `leave`; and `typing`.
//!
//! What a member was not handed is owed to them, and goes in the order it was written once a route reaches them, under the
//! name it first had, so that nothing is kept twice. Of a change to the group what goes is the group as it is then.
use super::outside::{GroupMember, GroupRecord, NetSent, envelope, is_true, number, says, says_some, to_friend, to_friend_now};
use super::{resend_after, texts};
use crate::chats::ChatState;
use crate::crypto::random;
use crate::files::{hex, is_hex};
use crate::json;
use crate::json::{Json, Map};
use crate::packets::envelope::Envelope;
use crate::running::{
    Core, Engine, friend_sound, friends_did, group_draft, group_member, group_note, group_save, group_text_in, group_text_out, group_text_state,
    group_typing, groups_kept,
};
use crate::text::units;
use crate::time::DAY;
use crate::{calls, wire};
use std::collections::{BTreeMap, HashSet, VecDeque};

wire! {
    /// A native phone keeps who the member is and how to show them separately.
    pub struct PhoneMember {
        pub id: String,
        pub key: String,
        pub address: String,
        pub shown: String,
        pub name: Option<String>,
        pub photo: Option<String>,
        pub admin: bool,
        pub me: bool,
    }
    pub struct PhoneGroupRoll {
        pub mine: Option<u32>,
        pub others: Vec<u32>,
    }
    pub struct PhoneGroup {
        pub id: String,
        pub name: String,
        pub v: i64,
        pub thread: i64,
        pub gone: bool,
        pub members: Vec<PhoneMember>,
    }
}

fn phone_member(m: &Json) -> Option<PhoneMember> {
    let address = m.maybe_str("address")?.unwrap_or_default();
    Some(PhoneMember {
        id: m.get_text("id")?,
        key: m.maybe_str("key")?.unwrap_or_default(),
        shown: m.maybe_str("shown")?.unwrap_or_else(|| address.clone()),
        address,
        name: m.maybe_str("name")?,
        photo: m.maybe_str("photo")?,
        admin: m.get("admin").and_then(Json::bool) == Some(true),
        me: m.get("me").and_then(Json::bool) == Some(true),
    })
}

calls! {
    now {
        pub fn phone_group_shown(text: &str) -> Option<PhoneGroup> {
            let j = Json::read(text)?;
            let number = |name, fallback| match j.get(name) {
                None | Some(Json::Null) => Some(fallback),
                Some(value) => value.whole(),
            };
            let rows = match j.get("members") {
                None | Some(Json::Null) => &[][..],
                Some(value) => value.list()?,
            };
            Some(PhoneGroup {
                id: j.get_text("id")?, name: j.maybe_str("name")?.unwrap_or_default(),
                v: number("v", 1)?, thread: number("thread", -1)?,
                gone: j.get("gone").and_then(Json::bool) == Some(true),
                members: rows.iter().map(phone_member).collect::<Option<_>>()?,
            })
        }
        pub fn phone_group_person(text: &str) -> Option<PhoneMember> {
            phone_member(&Json::read(text)?)
        }
        pub fn phone_group_stand_in(shown: &str) -> bool {
            shown.ends_with("@member.ghost-sms.com")
        }
        /// As the phone lists them. The first local row represents this account,
        /// and no row belonging to this account is another participant.
        pub fn phone_group_roll(local: Vec<bool>) -> PhoneGroupRoll {
            let mine = local.iter().position(|me| *me).map(|i| i as u32);
            let others = (0u32..).zip(local).filter_map(|(i, me)| (!me).then_some(i)).collect();
            PhoneGroupRoll { mine, others }
        }
        pub fn phone_group_admin(gone: bool, mine: Option<bool>) -> bool {
            !gone && mine == Some(true)
        }
        pub fn phone_group_owed_name() -> String {
            OWED.into()
        }
        /// The member the native phone names in a draft or in reply to Add.
        pub fn phone_group_member(text: &str, me: Option<&str>) -> Option<GroupMember> {
            draft_member(&Json::read(text)?, me, &[])
        }
        /// The phone returns the group id with the draft. Preserve its spelling of
        /// the name and its complete member list. The network reader has its own limits.
        pub fn phone_group_draft(text: &str, me: Option<&str>) -> Option<GroupRecord> {
            let j = Json::read(text)?;
            let admins = j.get("admins")?.list()?.iter().filter_map(Json::str).collect::<Vec<_>>();
            let members = j.get("members")?.list()?.iter().map(|m| draft_member(m, me, &admins)).collect::<Option<_>>()?;
            Some(GroupRecord { id: j.get_text("id")?, name: j.get_text("name")?, v: j.get("v")?.whole()?, gone: false, members })
        }
        pub fn phone_group_save(group: GroupRecord) -> String {
            let mut saved = json!({"id": group.id.as_str()}).into_map();
            saved.0.extend(state(&group).into_map().0);
            if group.gone {
                saved.set("gone", true);
            }
            Json::Map(saved).to_string()
        }
    }
    turn {
        /// Begins with the groups the phone keeps, and what members are still owed. Before friends are begun nobody is one.
        pub fn groups_begin(core: &mut Core) {
            let owed = Json::read(core.kept(OWED)).iter().filter_map(Json::list).flatten().filter_map(Owed::read).collect();
            groups_end(core);
            *core.groups = Groups { begun: true, owed, ..Groups::default() };
            read(core);
        }
        pub fn groups_end(core: &mut Core) {
            let left = std::mem::take(&mut *core.groups).fans;
            left.iter().for_each(|fan| friends_did(core, fan.ticket, true, None));
            [READ, SETTLE].iter().for_each(|timer| core.not_later(timer));
        }
        /// Makes a group out of friends, with the person as its admin. [`friends_did`] says which it is.
        pub fn group_make(core: &mut Core, ticket: u32, name: &str, addresses: Vec<&str>) {
            if addresses.is_empty() {
                return no(core, ticket, "A group needs someone in it");
            }
            if addresses.len() >= MOST {
                return no(core, ticket, FULL);
            }
            group_draft(core, &hex(&random::<16>()), units::trim(name), addresses, move |core, group| {
                let Some(group) = group else { return friends_did(core, ticket, false, None) };
                save(core, group, move |core, saved| {
                    let Some(group) = saved else { return friends_did(core, ticket, false, None) };
                    group_note(core, &group.id, &called("You made the group", &group.name));
                    tell(core, &group, &others(&group));
                    friends_did(core, ticket, true, Some(&group.id));
                });
            });
        }
        pub fn group_rename(core: &mut Core, ticket: u32, id: &str, name: &str) {
            let name = units::trim(name).to_owned();
            change(core, ticket, id, |group| {
                if name == group.name {
                    return None;
                }
                let said = if name.is_empty() { "You removed the group's name".into() } else { called("You named the group", &name) };
                group.name = name;
                Some((said, None))
            });
        }
        /// Adds a friend to a group.
        pub fn group_add(core: &mut Core, ticket: u32, id: &str, address: &str) {
            let Some(group) = as_admin(core, ticket, id) else { return };
            if group.members.len() >= MOST {
                return no(core, ticket, FULL);
            }
            let id = id.to_owned();
            group_member(core, address, move |core, member| {
                let Some(member) = member else { return friends_did(core, ticket, false, None) };
                let Some(mut group) = as_admin(core, ticket, &id) else { return };
                if of(&group, &member.id).is_some() || group.members.len() >= MOST {
                    return friends_did(core, ticket, true, None);
                }
                let new = member.id.clone();
                group.members.push(member);
                group.v += 1;
                changed(core, ticket, group, Vec::new(), move |group| format!("You added {}", label(of(group, &new))));
            });
        }
        /// Takes a member out of a group.
        pub fn group_remove(core: &mut Core, ticket: u32, id: &str, member: &str) {
            change(core, ticket, id, |group| {
                let at = group.members.iter().position(|it| it.id == member && !it.me)?;
                let gone = group.members.remove(at);
                Some((format!("You removed {}", label(Some(&gone))), Some(gone.id)))
            });
        }
        /// Makes a member an admin, or no longer one.
        pub fn group_set_admin(core: &mut Core, ticket: u32, id: &str, member: &str, admin: bool) {
            change(core, ticket, id, |group| {
                let one = group.members.iter_mut().find(|it| it.id == member && !it.me && it.admin != admin)?;
                one.admin = admin;
                let name = label(Some(one));
                Some((if admin { format!("You made {name} an admin") } else { format!("{name} is no longer an admin") }, None))
            });
        }
        /// Leaves a group. Its conversation is kept.
        pub fn group_leave(core: &mut Core, ticket: u32, id: &str) {
            let Some(group) = mine(core, ticket, id) else { return };
            // Told before it is left: nobody need be reached who is in no group with this phone.
            fan_out(core, &group, json!({"g": id, "do": "leave"}), After::Leave { group: id.into() }, ticket);
        }
        /// Sends words to everyone in a group. They did not go where the person is not in it or no route is up. Else they are
        /// kept in its conversation, as sent where a route took them for anyone.
        pub fn group_send(core: &mut Core, ticket: u32, id: &str, words: &str) {
            let up = core.friends.routes.up;
            let Some(group) = core.groups.here(id).filter(|_| up).cloned() else { return friends_did(core, ticket, false, None) };
            write(core, ticket, group, words.into(), hex(&random::<8>()), false);
        }
        /// Tells those of a group who are using the app now that the person is typing there, or has stopped.
        pub fn group_types(core: &mut Core, id: &str, on: bool) {
            let up = core.friends.routes.up;
            let Some(to) = core.groups.here(id).filter(|_| up).map(others) else { return };
            let said = Envelope { ack: false, ..envelope(core, "group", json!({"g": id, "do": "typing", "on": on})) };
            to.iter().for_each(|to| to_friend_now(core, to, said.clone()));
        }
    }
}

/// The most people in a group: as many as one packet can tell with room to spare.
const MOST: usize = 50;
const FULL: &str = "A group can have 50 people";
const OWED: &str = "groups_owed";
/// How long something is owed, and the most that is.
const OWED_FOR: i64 = 7 * DAY;
const MOST_OWED: usize = 300;
const READ: &str = "groups read";
const SETTLE: &str = "groups settle";
const SETTLES: i64 = 300;

#[derive(Default)]
pub struct Groups {
    begun: bool,
    /// Whether what the phone keeps was read, and how often in a row it could not be.
    read: bool,
    failed: i64,
    all: BTreeMap<String, GroupRecord>,
    /// The oldest first.
    owed: Vec<Owed>,
    settling: Option<Settling>,
    fans: Vec<Fan>,
}

impl Engine for Groups {}

/// Something a member was not handed: words, or, with none, how the group is now.
#[derive(Clone)]
struct Owed {
    group: String,
    to: String,
    /// The name and time its envelope first had.
    id: String,
    at: i64,
    words: Option<String>,
}

/// What is owed, being sent one after another. Whatever comes after one that can't go to a member waits behind it.
struct Settling {
    left: VecDeque<String>,
    blocked: HashSet<String>,
}

/// One thing on its way to every member.
struct Fan {
    /// The person's act it is for.
    ticket: u32,
    left: usize,
    after: After,
}

enum After {
    Text { row: i64, words: String, missed: Vec<Owed>, took: bool },
    Leave { group: String },
}

impl Owed {
    fn read(it: &Json) -> Option<Self> {
        let it = it.map()?;
        let text = |key| Some(says(it, key)?.into_owned());
        if it.get("t").is_some_and(|words| !words.is_null() && words.text().is_none()) {
            return None;
        }
        Some(Self { group: text("g")?, to: text("to")?, id: text("i")?, at: number(it.get("at"))?, words: text("t") })
    }
    fn write(&self) -> Json {
        json!({"g": self.group.as_str(), "to": self.to.as_str(), "i": self.id.as_str(), "at": self.at}).and("t", self.words.as_deref())
    }
}

/// A group as it is told: `{name, v, members: [{i, k, a}], admins: [i]}`, each member with the name of their key, the key and
/// the address an admin has for them.
fn state(group: &GroupRecord) -> Json {
    let member = |it: &GroupMember| json!({"i": it.id.as_str(), "k": it.key.as_str(), "a": it.address.as_str()});
    let admins: Vec<_> = group.members.iter().filter(|it| it.admin).map(|it| it.id.clone()).collect();
    json!({"name": group.name.as_str(), "v": group.v, "members": group.members.iter().map(member).collect::<Vec<_>>(), "admins": admins})
}

fn draft_member(j: &Json, me: Option<&str>, admins: &[&str]) -> Option<GroupMember> {
    let id = j.get_text("i")?;
    Some(GroupMember {
        me: Some(id.as_str()) == me,
        admin: admins.contains(&id.as_str()),
        id,
        key: j.get_text("k")?,
        address: j.maybe_str("a")?.unwrap_or_default(),
        name: String::new(),
    })
}

fn read_state(it: &Json, id: &str, me: &str) -> Option<GroupRecord> {
    let it = it.map()?;
    let list = |key| it.get(key).and_then(Json::list).unwrap_or_default().iter().take(MOST + 1);
    let admins: Vec<_> = list("admins").filter_map(Json::str).collect();
    let member = |it: &Json| {
        let it = it.map()?;
        let (id, address) = (says(it, "i")?.into_owned(), says(it, "a").unwrap_or_default().into_owned());
        let (admin, me) = (admins.contains(&id.as_str()), id == me);
        Some(GroupMember { key: says(it, "k")?.into_owned(), address, name: String::new(), admin, me, id })
    };
    let name = units::trim(&says(it, "name").unwrap_or_default()).into();
    Some(GroupRecord { id: id.into(), name, v: number(it.get("v")).unwrap_or(1), gone: false, members: list("members").filter_map(member).collect() })
}

impl Groups {
    pub fn are_read(&self) -> bool {
        self.read
    }
    /// A group the person is in.
    fn here(&self, id: &str) -> Option<&GroupRecord> {
        self.all.get(id).filter(|it| self.begun && !it.gone)
    }
}

fn of<'a>(group: &'a GroupRecord, id: &str) -> Option<&'a GroupMember> {
    group.members.iter().find(|it| it.id == id)
}
fn others(group: &GroupRecord) -> Vec<String> {
    group.members.iter().filter(|it| !it.me).map(|it| it.id.clone()).collect()
}
fn am_admin(group: &GroupRecord) -> bool {
    !group.gone && group.members.iter().any(|it| it.me && it.admin)
}

/// What someone is called in a line about the group.
fn label(member: Option<&GroupMember>) -> &str {
    match member {
        Some(it) if it.me => "You",
        Some(it) if !it.name.is_empty() => &it.name,
        _ => "Someone",
    }
}

fn called(what: &str, name: &str) -> String {
    if name.is_empty() { what.into() } else { format!("{what} \"{name}\"") }
}

fn no(core: &mut Core, ticket: u32, why: &str) {
    friends_did(core, ticket, false, Some(why));
}

fn mine(core: &mut Core, ticket: u32, id: &str) -> Option<GroupRecord> {
    let group = core.groups.here(id).cloned();
    if group.is_none() {
        no(core, ticket, "Not in that group");
    }
    group
}

fn as_admin(core: &mut Core, ticket: u32, id: &str) -> Option<GroupRecord> {
    let group = mine(core, ticket, id)?;
    if !am_admin(&group) {
        no(core, ticket, "Only an admin of the group can change it");
        return None;
    }
    Some(group)
}

/// Changes a group as its admin. `what` does so and answers the line about it, and whom it took out; none where there is
/// nothing to change.
fn change(core: &mut Core, ticket: u32, id: &str, what: impl FnOnce(&mut GroupRecord) -> Option<(String, Option<String>)>) {
    let Some(mut group) = as_admin(core, ticket, id) else { return };
    match what(&mut group) {
        Some((line, gone)) => {
            group.v += 1;
            changed(core, ticket, group, gone.into_iter().collect(), move |_| line);
        }
        None => friends_did(core, ticket, true, None),
    }
}

/// Has the phone keep the person's words under a name, `again` where nothing was heard of it (as [`texts::send`] does), and
/// sends them.
fn write(core: &mut Core, ticket: u32, group: GroupRecord, words: String, id: String, again: bool) {
    group_text_out(core, &group.id.clone(), &words.clone(), &id.clone(), move |core, row| match row {
        Some(row) => {
            let body = json!({"g": group.id.as_str(), "do": "text", "t": words.as_str()});
            fan_out(core, &group, body, After::Text { row, words, missed: Vec::new(), took: others(&group).is_empty() }, ticket);
        }
        None if !again => write(core, ticket, group, words, id, true),
        None => friends_did(core, ticket, false, None),
    });
}

/// Keeps a group as the person changed it, and tells everyone in it and `too`: one who was taken out learns of it so.
fn changed(core: &mut Core, ticket: u32, group: GroupRecord, too: Vec<String>, line: impl FnOnce(&GroupRecord) -> String + Send + 'static) {
    save(core, group, move |core, saved| {
        let Some(group) = saved else { return friends_did(core, ticket, false, None) };
        group_note(core, &group.id, &line(&group));
        let mut to = others(&group);
        to.extend(too);
        tell(core, &group, &to);
        friends_did(core, ticket, true, None);
    });
}

/// Reads the groups the phone keeps, once more after a while where it can't be done: the app may have slept meanwhile.
fn read(core: &mut Core) {
    groups_kept(core, |core, all| {
        let groups = &mut *core.groups;
        if !groups.begun {
            return;
        }
        let Some(all) = all else {
            groups.failed += 1;
            return core.later(READ, resend_after(core.groups.failed), read);
        };
        groups.failed = 0;
        groups.all = all.into_iter().map(|one| (one.id.clone(), one)).collect();
        groups.read = true;
        settle(core);
    });
}

/// Has the phone keep a group, and goes on with it as the phone then has it, everyone under what they are called there.
fn save(core: &mut Core, group: GroupRecord, then: impl FnOnce(&mut Core, Option<GroupRecord>) + Send + 'static) {
    let (id, v) = (group.id.clone(), group.v);
    // What comes meanwhile is held against it.
    core.groups.all.insert(id.clone(), group.clone());
    group_save(core, group, move |core, saved| {
        if !core.groups.begun {
            return then(core, None);
        }
        match &saved {
            Some(saved) if core.groups.all.get(&id).is_some_and(|it| it.v == v && it.gone == saved.gone) => {
                core.groups.all.insert(id, saved.clone());
            }
            Some(_) => {}
            None => read(core),
        }
        then(core, saved);
    });
}

/// Tells people how a group is now. Whoever no route takes it for is owed it.
fn tell(core: &mut Core, group: &GroupRecord, to: &[String]) {
    let body = json!({"g": group.id.as_str(), "do": "state", "s": state(group)});
    for to in to {
        let said = envelope(core, "group", body.clone());
        let owed = Owed { group: group.id.clone(), to: to.clone(), id: said.id.clone(), at: said.at, words: None };
        to_friend(core, to, said, false, move |core, sent| {
            let sent = sent.unwrap_or_else(NetSent::lost);
            if sent.sent {
                woken(core, &owed.to, &sent);
            } else if sent.known {
                owe(core, vec![owed]);
            }
        });
    }
}

/// The relay keeps something for someone whose app may be closed.
fn woken(core: &mut Core, to: &str, sent: &NetSent) {
    if sent.held && !sent.acked {
        texts::wake(core, to);
    }
}

/// Sends `body` to every member of a group, and does what is to be done after all have been tried.
fn fan_out(core: &mut Core, group: &GroupRecord, body: Json, after: After, ticket: u32) {
    let to = others(group);
    core.groups.fans.push(Fan { ticket, left: to.len() + 1, after });
    for to in to {
        let said = envelope(core, "group", body.clone());
        let (group, id, at) = (group.id.clone(), said.id.clone(), said.at);
        to_friend(core, &to.clone(), said, false, move |core, sent| {
            let sent = sent.unwrap_or_else(NetSent::lost);
            woken(core, &to, &sent);
            if let Some(Fan { after: After::Text { missed, took, words, .. }, .. }) = core.groups.fans.iter_mut().find(|it| it.ticket == ticket) {
                *took |= sent.sent;
                if sent.known && !sent.sent {
                    missed.push(Owed { group, to, id, at, words: Some(words.clone()) });
                }
            }
            tried(core, ticket);
        });
    }
    tried(core, ticket);
}

/// One of those things was tried, and with the last all of it is over.
fn tried(core: &mut Core, ticket: u32) {
    let fans = &mut core.groups.fans;
    let Some(at) = fans.iter().position(|it| it.ticket == ticket) else { return };
    fans[at].left -= 1;
    if fans[at].left > 0 {
        return;
    }
    match fans.remove(at).after {
        After::Text { row, missed, took, .. } => {
            group_text_state(core, row, if took { ChatState::Sent } else { ChatState::Failed });
            // Handed to nobody, it has failed, and is the person's to send again.
            if took {
                owe(core, missed);
            }
            friends_did(core, ticket, true, None);
        }
        After::Leave { group: id } => {
            let Some(mut group) = core.groups.here(&id).cloned() else { return friends_did(core, ticket, true, None) };
            group.gone = true;
            save(core, group, move |core, saved| {
                if saved.is_some() {
                    group_note(core, &id, "You left the group");
                }
                friends_did(core, ticket, saved.is_some(), None);
            });
        }
    }
}

// --- what is owed

/// One change of a group takes the place of another, since what goes is the group as it is then.
fn owe(core: &mut Core, missed: Vec<Owed>) {
    let owed = &mut core.groups.owed;
    for one in missed {
        if one.words.is_none() {
            owed.retain(|it| it.words.is_some() || (&it.group, &it.to) != (&one.group, &one.to));
        }
        owed.push(one);
    }
    owed.drain(..owed.len().saturating_sub(MOST_OWED));
    keep_owed(core);
}

fn keep_owed(core: &mut Core) {
    let all: Vec<_> = core.groups.owed.iter().map(Owed::write).collect();
    if !(all.is_empty() && core.kept(OWED).is_empty()) {
        core.keep(OWED, Json::from(all).to_string());
    }
}

/// The routes are others than they were, and may reach someone who is owed something.
pub fn routes_changed(core: &mut Core) {
    if !core.groups.owed.is_empty() {
        core.later(SETTLE, SETTLES, settle);
    }
}

/// Sends what is owed to whoever a route now takes it for.
fn settle(core: &mut Core) {
    let groups = &mut *core.groups;
    if !groups.read || groups.settling.is_some() || groups.owed.is_empty() || !core.friends.routes.up {
        return;
    }
    groups.settling = Some(Settling { left: groups.owed.iter().map(|it| it.id.clone()).collect(), blocked: HashSet::new() });
    settle_on(core);
}

fn settle_on(core: &mut Core) {
    let had = core.groups.owed.len();
    while let Some(id) = core.groups.settling.as_mut().and_then(|it| it.left.pop_front()) {
        let Some(at) = core.groups.owed.iter().position(|it| it.id == id) else { continue };
        let one = core.groups.owed[at].clone();
        let Some(said) = still_owed(core, &one) else {
            core.groups.owed.remove(at);
            continue;
        };
        if core.groups.settling.as_ref().is_some_and(|it| it.blocked.contains(&one.to)) {
            continue;
        }
        if core.groups.owed.len() != had {
            keep_owed(core);
        }
        return to_friend(core, &one.to.clone(), said, false, move |core, sent| {
            let sent = sent.unwrap_or_else(NetSent::lost);
            if sent.sent {
                core.groups.owed.retain(|it| it.id != one.id);
                keep_owed(core);
                woken(core, &one.to, &sent);
            } else if let Some(settling) = &mut core.groups.settling {
                settling.blocked.insert(one.to);
            }
            settle_on(core);
        });
    }
    core.groups.settling = None;
    if core.groups.owed.len() != had {
        keep_owed(core);
    }
}

/// What is owed, as it goes now. Nothing is after a while, to one who is no member any more, or where this phone may not
/// speak for the group.
fn still_owed(core: &Core, one: &Owed) -> Option<Envelope> {
    let group = core.groups.here(&one.group).filter(|_| core.now - one.at <= OWED_FOR)?;
    let id = one.group.as_str();
    if let Some(words) = &one.words {
        of(group, &one.to)?;
        return Some(Envelope { id: one.id.clone(), at: one.at, ..envelope(core, "group", json!({"g": id, "do": "text", "t": words.as_str()})) });
    }
    am_admin(group).then(|| envelope(core, "group", json!({"g": id, "do": "state", "s": state(group)})))
}

// --- what comes

/// An envelope of a group's.
pub fn heard(core: &mut Core, from: &str, said: &Envelope) {
    let Some(id) = says(&said.body, "g").filter(|id| is_hex(id, 32)) else { return };
    let member = core.groups.here(&id).and_then(|group| of(group, from));
    match says(&said.body, "do").as_deref() {
        Some("state") => heard_state(core, &id, from, &said.body),
        Some("text") if member.is_some() => {
            if let Some(words) = says_some(&said.body, "t") {
                group_text_in(core, &id, from, &words, said.at);
            }
        }
        Some("leave") if member.is_some() => heard_leaving(core, &id, from),
        Some("typing") if member.is_some() => group_typing(core, &id, from, is_true(said.body.get("on")), said.at),
        _ => {}
    }
}

/// A member is going, by their own word, and the count stays as it is.
fn heard_leaving(core: &mut Core, id: &str, who: &str) {
    let mut group = core.groups.all[id].clone();
    let line = format!("{} left", label(of(&group, who)));
    group.members.retain(|it| it.id != who);
    // With the last admin gone the member whose name is the lowest is one now, which every phone works out alike.
    if group.members.iter().all(|it| !it.admin)
        && let Some(first) = group.members.iter_mut().min_by(|a, b| a.id.cmp(&b.id))
    {
        first.admin = true;
    }
    save(core, group, move |core, saved| {
        if let Some(group) = saved {
            group_note(core, &group.id, &line);
        }
    });
}

/// How a group is, from an admin of it: joined where a friend asks for that, or changed, where it is newer and from an admin
/// of the group as this phone has it. A line in its conversation says each thing that is other than it was.
fn heard_state(core: &mut Core, id: &str, from: &str, body: &Map) {
    let me = core.me.clone();
    let Some(mut next) = body.get("s").and_then(|it| read_state(it, id, &me)) else { return };
    let am_in = of(&next, &me).is_some();
    if me.is_empty() || next.members.len() > MOST || !of(&next, from).is_some_and(|it| it.admin) {
        return;
    }
    let mine = core.groups.here(id).cloned();
    let may = match &mine {
        None => am_in && core.friends.people.is_friend(from),
        Some(mine) => of(mine, from).is_some_and(|it| it.admin) && next.v > mine.v,
    };
    if !may {
        return;
    }
    // Whoever sent it knows their own number least.
    let had = core.groups.all.get(id).and_then(|it| of(it, from)).map(|it| it.address.clone());
    let known = core.friends.people.address_of(from).map(Into::into).or(had).unwrap_or_default();
    for it in next.members.iter_mut().filter(|it| it.id == from && it.address.is_empty()) {
        it.address.clone_from(&known);
    }
    let from = from.to_owned();
    let Some(mine) = mine else {
        return save(core, next, move |core, saved| {
            let Some(group) = saved else { return };
            friend_sound(core);
            let who = label(of(&group, &from));
            let line = if group.name.is_empty() { format!("{who} added you to a group") } else { format!("{who} added you to \"{}\"", group.name) };
            group_note(core, &group.id, &line);
        });
    };
    if !am_in {
        // Kept as it was, and left.
        let line = format!("{} removed you", label(of(&mine, &from)));
        return save(core, GroupRecord { gone: true, v: next.v, ..mine }, move |core, saved| {
            if let Some(group) = saved {
                group_note(core, &group.id, &line);
            }
        });
    }
    save(core, next, move |core, saved| {
        if let Some(group) = saved {
            differences(&mine, &group, label(of(&group, &from))).iter().for_each(|line| group_note(core, &group.id, line));
        }
    });
}

/// What `who` changed about a group, a line for each.
fn differences(before: &GroupRecord, now: &GroupRecord, who: &str) -> Vec<String> {
    let mut lines = Vec::new();
    if now.name != before.name {
        lines.push(if now.name.is_empty() { format!("{who} removed the group's name") } else { format!("{who} named the group \"{}\"", now.name) });
    }
    let new = now.members.iter().filter(|it| of(before, &it.id).is_none());
    lines.extend(new.map(|it| format!("{who} added {}", label(Some(it)))));
    let gone = before.members.iter().filter(|it| of(now, &it.id).is_none());
    lines.extend(gone.map(|it| format!("{who} removed {}", label(Some(it)))));
    for it in now.members.iter().filter(|it| of(before, &it.id).is_some_and(|had| had.admin != it.admin)) {
        let name = label(Some(it));
        lines.push(if it.admin { format!("{who} made {name} an admin") } else { format!("{name} is no longer an admin") });
    }
    lines
}

#[test]
fn phone_records_keep_the_listed_address_apart_from_its_stand_in() {
    let old = Json::read(include_str!("../../vectors/groups_display_v1.json")).unwrap();
    for row in old.list().unwrap() {
        let [input, expected] = row.list().unwrap() else { panic!() };
        let g = phone_group_shown(&input.to_string()).unwrap();
        let admin = phone_group_admin(g.gone, g.members.iter().find(|it| it.me).map(|it| it.admin));
        let members = g
            .members
            .into_iter()
            .map(|m| {
                let stand = phone_group_stand_in(&m.shown);
                json!([m.id, m.key, m.address, m.shown, m.name, m.photo, m.me, m.admin, stand])
            })
            .collect::<Vec<_>>();
        assert_eq!(json!([g.id, g.name, g.v, g.thread, g.gone, admin, members]), *expected);
    }
}
