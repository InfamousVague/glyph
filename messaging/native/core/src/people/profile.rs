//! What this account and its friends say of themselves to each other: a profile, a wallet, whom they vouch for and what
//! they play. All of it is sealed, but the part that goes with a request.
use super::friend::{ASKED, BLOCKED, Friend, INVITED, Said, YES, is_banner};
use super::list::{Place, let_go, put};
use super::outside::{FriendNews, Way, friend_did, friend_news, say, sign};
use super::{Did, FriendVouches, No, People, devices, homes, name_watch};
use crate::json;
use crate::json::{Json, Map};
use crate::running::{Core, Next};
use crate::signed::{Vouch, WalletWord, is_username, newer_wallet, split_username, tidy_username};
use crate::text::units;
use crate::time::{HOUR, MINUTE};
use std::collections::VecDeque;

/// How long after a change of the vouches held friends are told, and how many a friend may change in an hour before the
/// rest waits for the next.
const TELL_AFTER: i64 = 3 * MINUTE;
const CHANGES_AN_HOUR: usize = 4;
const TELL: &str = "people: tell of vouches";
const KEEP: &str = "people: keep the vouches";
/// How much one packet holds of a profile. A banner that would not fit goes after it, alone.
const ROOM: usize = 54 * 1024;

/// This account's word on its wallet, and which friends have it.
#[derive(Default)]
pub struct Wallet {
    word: Option<WalletWord>,
    told: Vec<String>,
    /// It is being signed.
    signing: bool,
}

impl Wallet {
    pub fn read(kept: &str, id: &str, key: &str) -> Self {
        let kept = Json::read(kept).unwrap_or(Json::Null);
        let word = kept.get("w").and_then(WalletWord::read).filter(|word| word.is_from(id, key));
        let told = kept.get("d").and_then(Json::list).filter(|_| word.is_some()).unwrap_or_default();
        Self { word, told: told.iter().filter_map(Json::str).map(Into::into).collect(), signing: false }
    }
}

/// Says something to one friend after another, each once it went to the one before.
fn to_each(core: &mut Core, mut ids: VecDeque<String>, tell: fn(&mut Core, &str, Next)) {
    if let Some(id) = ids.pop_front() {
        tell(core, &id, Box::new(move |core| to_each(core, ids, tell)));
    }
}

fn to_friends(core: &mut Core, tell: fn(&mut Core, &str, Next)) {
    let friends = core.people.friend_ids().into();
    to_each(core, friends, tell);
}

/// What anybody is told who is asked to be friends.
pub fn said_openly(people: &People) -> Map {
    let mut all = Map::default();
    let Some(mine) = &people.mine else { return all };
    let pictures = mine.pictures.as_ref();
    let object = |text: &str| Json::read(text).unwrap_or_else(|| Map::default().into());
    for (name, text) in [("u", &mine.username), ("n", &mine.name), ("b", &mine.bio)] {
        all.set(name, &**text);
    }
    if let Some(it) = pictures.filter(|it| !it.picture.is_empty()) {
        all.set("p", &*it.picture);
    }
    if let Some(it) = pictures.filter(|it| it.sharp != it.picture) {
        all.set("pp", &*it.sharp);
    }
    all.set("st", &*mine.status);
    all.set("l", object(&mine.links));
    all.set("cx", object(&mine.cosmetics));
    all
}

/// Tells a friend this account's whole profile, as a yes to their request (`yes`) or as news (`me`).
pub fn tell(core: &mut Core, id: &str, word: &str, then: impl FnOnce(&mut Core) + Send + 'static) {
    let people: &People = &core.people;
    let mut body = Map(vec![("s".into(), word.into())]);
    body.0.extend(said_openly(people).0);
    let own = people.mine.as_ref().and_then(|mine| Json::read(&mine.own));
    body.set("ol", own.unwrap_or_else(|| Json::List(Vec::new())));
    if let Some(word) = &people.wallet.word {
        body.set("sw", word.to_json());
    }
    body.0.extend(people.vouches.to_tell(id, core.now).0);
    let banner = people.mine.as_ref().and_then(|mine| mine.pictures.as_ref()).map(|it| &*it.banner).unwrap_or_default();
    let banner = if is_banner(banner) { banner } else { "" };
    let alone = !banner.is_empty() && units::length(&Json::from(body.clone()).to_string()) + banner.len() + 8 > ROOM;
    let after = alone.then(|| json!({"s": "bn", "bp": banner}));
    if !alone {
        body.set("bp", banner);
    }
    let id = id.to_owned();
    say(core, &id.clone(), "buddy", body, Way::Sealed, move |core, went| {
        if went.sent {
            told_of_vouches(core, &id);
            if let Some(after) = after {
                return say(core, &id, "buddy", after, Way::Sealed, |core, _| then(core));
            }
        }
        then(core);
    });
}

/// Tells every friend the profile again, after it changed.
pub fn share(core: &mut Core) {
    to_friends(core, |core, id, next| tell(core, id, "me", next));
}

/// Tells every friend what this person plays or listens to; nothing, where `playing` is empty.
pub fn say_playing(core: &mut Core, playing: &str) {
    let body = match Json::read(playing) {
        Some(playing) => json!({"s": "ga", "ga": playing}),
        None => json!({"s": "ga"}),
    };
    core.people.friend_ids().iter().for_each(|id| say(core, id, "buddy", body.clone(), Way::Sealed, |_, _| {}));
}

/// Something of a friend, or of someone who was asked, that the seal says is from them.
pub fn heard(core: &mut Core, from: &str, body: &Json) {
    let Some(had) = core.people.get(from).filter(|it| !it.is(BLOCKED)).cloned() else { return };
    let word = body.get_str("s").unwrap_or_default();
    heard_name(core, &had, word, body);
    let friend = had.is(YES);
    match word {
        "yes" if friend || had.is(ASKED) => {
            take(core, had.clone(), body);
            if !friend {
                core.people.set_unreached(from, false);
                friend_news(core, from, FriendNews::SaidYes, "");
                homes::tell(core, from, |_| {});
            }
        }
        "me" if friend => take(core, had, body),
        "bn" if friend => {
            if let Some(banner) = Said::read(body).banner {
                put(core, Friend { banner, ..had });
            }
        }
        "sw" if friend => take_wallet(core, had, body),
        "vo" if friend => heard_vouches(core, &had, body),
        "ga" if friend => friend_news(core, from, FriendNews::Plays, &body.get("ga").map_or(String::new(), Json::to_string)),
        // Who only asked was no friend yet: there is nobody to note as let go of.
        "no" | "end" if had.is(INVITED) => core.people.take_out(from),
        "no" | "end" => let_go(core, from),
        _ => {}
    }
}

/// A friend goes by another username than they are known by: that is for the watch on names to ask about.
fn heard_name(core: &mut Core, had: &Friend, word: &str, body: &Json) {
    let Some(name) = body.get("u").and_then(Json::str).filter(|name| is_username(name)) else { return };
    let here = core.people.held(&had.id).is_some_and(|it| it.place == Place::Here);
    let bare = split_username(&had.username).1.is_none();
    if matches!(word, "yes" | "me") && bare && here && tidy_username(name) != had.username {
        name_watch::said_name(core, &had.id, name);
    }
}

fn take(core: &mut Core, mut friend: Friend, body: &Json) {
    let had = friend.clone();
    friend.state = YES.into();
    friend.take(Said::read(body));
    if let Some(word) = body.get("sw").and_then(|said| newer_wallet(friend.wallet.as_ref(), said, &friend.id, &friend.key, core.now)) {
        friend.wallet = Some(word);
    }
    put(core, friend);
    heard_vouches(core, &had, body);
}

fn take_wallet(core: &mut Core, friend: Friend, body: &Json) {
    let word = body.get("sw").and_then(|said| newer_wallet(friend.wallet.as_ref(), said, &friend.id, &friend.key, core.now));
    if word.is_some() {
        put(core, Friend { wallet: word, ..friend });
    }
}

/// Says that this account's wallet is `address`, signed, to every friend who does not have that yet.
pub fn say_wallet(core: &mut Core, chain: i64, address: &str) {
    let wallet = &mut core.people.wallet;
    let same = wallet.word.as_ref().is_some_and(|word| word.chain == chain && word.address.eq_ignore_ascii_case(address));
    if wallet.signing || same {
        return;
    }
    let Some(mut word) = WalletWord::unsigned(chain, address, wallet.word.as_ref(), core.now) else { return };
    core.people.wallet.signing = true;
    let me = core.people.me.id.clone();
    sign(core, &me, &word.words_to_sign(&me), move |core, signature| {
        core.people.wallet.signing = false;
        if let Some(signature) = signature.and_then(|it| it.try_into().ok()) {
            word.signature = signature;
            core.people.wallet = Wallet { word: Some(word), ..Wallet::default() };
            keep_wallet(core);
            tell_wallet(core);
        }
    });
}

fn keep_wallet(core: &mut Core) {
    let Wallet { word, told, .. } = &core.people.wallet;
    let kept = json!({"w": word.as_ref().map_or(Json::Null, WalletWord::to_json), "d": told.clone()}).to_string();
    core.keep(&format!("buddies_wallet:{}", core.people.me.id), kept);
}

pub fn tell_wallet(core: &mut Core) {
    if core.people.wallet.word.is_some() {
        let lacks = core.people.friend_ids().into_iter().filter(|id| !core.people.wallet.told.contains(id)).collect();
        to_each(core, lacks, tell_wallet_to);
    }
}

fn tell_wallet_to(core: &mut Core, id: &str, next: Next) {
    let Some(word) = core.people.wallet.word.clone() else { return next(core) };
    let (id, body) = (id.to_owned(), json!({"s": "sw", "sw": word.to_json()}));
    say(core, &id.clone(), "buddy", body, Way::Sealed, move |core, went| {
        let wallet = &mut core.people.wallet;
        if went.sent && wallet.word.as_ref() == Some(&word) && !wallet.told.contains(&id) {
            wallet.told.push(id);
            keep_wallet(core);
        }
        next(core);
    });
}

pub fn keep_vouches(core: &mut Core) {
    core.not_later(KEEP);
    let now = core.now;
    let kept = core.people.vouches.write(now);
    core.keep(&format!("vouches:{}", core.people.me.id), kept);
}

/// A friend was told which vouches this account holds.
fn told_of_vouches(core: &mut Core, id: &str) {
    let now = core.now;
    core.people.vouches.told(id, now);
    if !core.is_later(KEEP) {
        core.later(KEEP, 2_000, keep_vouches);
    }
}

/// Has every friend told of the vouches this account holds, if they are others than they were told of.
pub fn tell_vouches_soon(core: &mut Core, ms: i64) {
    if !core.is_later(TELL) {
        core.later(TELL, ms, tell_vouches);
    }
}

pub fn tell_vouches_if_owed(core: &mut Core) {
    if core.people.vouches.owes(core.now).is_some() && core.people.friends().next().is_some() {
        tell_vouches_soon(core, TELL_AFTER);
    }
}

fn tell_vouches(core: &mut Core) {
    let Some(owed) = core.people.vouches.owes(core.now) else { return };
    for id in core.people.friend_ids() {
        let mut body = Map(vec![("s".into(), "vo".into())]);
        body.0.extend(core.people.vouches.to_tell(&id, core.now).0);
        say(core, &id.clone(), "buddy", body, Way::Sealed, move |core, went| {
            if went.sent {
                told_of_vouches(core, &id);
            }
        });
    }
    core.people.vouches.told_all(owed);
    keep_vouches(core);
}

/// Vouches for a friend, or takes it back: signed, for them and for this account's other devices.
pub fn vouch(core: &mut Core, number: u32, id: &str, on: bool) {
    let Some(friend) = core.people.friend(id) else { return friend_did(core, number, Did::no(No::OnlyFriends)) };
    let (id, key) = (friend.id.clone(), friend.key.clone());
    let mut word = core.people.vouches.word(&id, &key, on, core.now);
    let me = core.people.me.id.clone();
    sign(core, &me, &word.words_to_sign(&key), move |core, signature| {
        let Some(signature) = signature.and_then(|it| it.try_into().ok()) else { return friend_did(core, number, Did::no(No::NotSigned)) };
        if core.people.friend(&id).is_none_or(|it| it.key != key) {
            return friend_did(core, number, Did::no(No::OnlyFriends));
        }
        word.signature = signature;
        let body = word.whole();
        core.people.vouches.give(word);
        keep_vouches(core);
        devices::tell_vouches(core, false, true);
        say(core, &id.clone(), "vouch", body, Way::Sealed, move |core, _| friend_did(core, number, Did::of(&id)));
    });
}

pub fn hide_vouches(core: &mut Core, hide: bool) {
    core.people.vouches.hide(hide);
    keep_vouches(core);
    tell_vouches_soon(core, TELL_AFTER);
}

/// A friend vouched for this account, or took it back.
pub fn heard_vouch(core: &mut Core, from: &str, body: &Json) {
    let now = core.now;
    let Some(key) = core.people.friend(from).map(|it| it.key.clone()) else { return };
    if !core.people.vouches.heard(body, from, &key, now) {
        return;
    }
    keep_vouches(core);
    let Some(held) = core.people.held_mut(from) else { return };
    held.vouched.retain(|at| (0..HOUR).contains(&(now - at)));
    let wait = if held.vouched.len() < CHANGES_AN_HOUR {
        held.vouched.push(now);
        TELL_AFTER
    } else {
        HOUR - (now - held.vouched[0])
    };
    tell_vouches_soon(core, wait);
}

/// A friend's profile said who vouches for them.
fn heard_vouches(core: &mut Core, friend: &Friend, body: &Json) {
    if body.get("vo").is_none() {
        return;
    }
    let now = core.now;
    let People { vouches, all, .. } = &mut *core.people;
    let key_of = |id: &str| all.iter().find(|it| it.friend.id == id && it.friend.is(YES)).map(|it| it.friend.key.clone());
    vouches.heard_carried(&friend.id, &friend.key, body, now, key_of);
    keep_vouches(core);
}

/// Someone is no friend any more. Friends are told that their vouch does not count here now.
pub fn forget_vouches(core: &mut Core, id: &str) {
    let now = core.now;
    let vouched = core.people.vouches.forget(id, now);
    keep_vouches(core);
    if vouched {
        tell_vouches_soon(core, TELL_AFTER);
    }
}

impl People {
    /// Who vouches for someone, or for this account where `id` is empty; and until when this account does.
    pub fn vouches_of(&self, id: &str) -> FriendVouches {
        let of = if id.is_empty() { Some((&self.me.id, &self.me.key)) } else { self.get(id).map(|it| (&it.id, &it.key)) };
        let Some((of, key)) = of else { return FriendVouches { by: Vec::new(), until: None } };
        let friends = self.shown().into_iter().map(|it| (&*it.id, &*it.key));
        let by = self.vouches.vouchers(of, key, friends, self.minute).into_iter().map(Into::into).collect();
        FriendVouches { by, until: self.vouches.given_to(of, key, self.minute).map(Vouch::until) }
    }
}
