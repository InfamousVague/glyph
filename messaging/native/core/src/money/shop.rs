//! The Stardust balance the relay last gave, and the pieces that may be bought or worn with it.
use super::gifts::Gifts;
use super::outside;
use super::spending;
use super::stardust::relay::OnChain;
use super::stardust::{Request, What};
use super::told::Ask;
use super::wallet::{MoneyNo, to_app};
use crate::account::profile::{
    Profile,
    worn::{self, Kind, Piece, Worn},
};
use crate::json::Json;
use crate::relays::choice::official;
use crate::running::Core;
use crate::time::MINUTE;
use crate::{calls, names, wire};
use std::collections::HashSet;

names! {
    pub enum ShopAction { Preview, Review, PutOn, TakeOff }
    pub enum ShopButton { Buy, PutOn, LevelUp, Worn, None }
}
wire! {
    pub struct ShopLevelInput<'a> {
        pub item: &'a str,
        pub held: Vec<String>,
        pub worn: &'a str,
        pub choices: &'a str,
        pub store: bool,
        pub spends: bool,
        pub key: Option<&'a str>,
        pub value: Option<&'a str>,
    }
    pub struct ShopGift {
        pub id: Option<String>,
        pub count: i64,
        pub why: String,
        pub badge: Option<String>,
        pub away: bool,
    }
    pub struct ShopBalance {
        pub count: i64,
        pub special: Vec<String>,
        pub showcase: String,
        pub packs: Vec<String>,
        pub owned: Vec<String>,
        pub held: Vec<String>,
        pub locked: String,
        pub chain: Option<OnChain>,
        pub gifts: Vec<ShopGift>,
    }
    pub struct ShopLevel {
        pub level: i64,
        pub top: i64,
        pub next_price: Option<i64>,
        pub purchase: Option<String>,
        pub picked: Vec<String>,
        pub options: Vec<bool>,
        pub worn: bool,
        pub wear_as: String,
    }
    pub struct ShopItem {
        pub id: String,
        pub price: i64,
        pub level: i64,
        pub next: Option<i64>,
        pub next_price: Option<i64>,
        pub worn: bool,
        pub button: ShopButton,
    }
    pub struct ShopSet {
        pub name: String,
        pub scene: String,
        pub items: Vec<String>,
    }
    pub struct ShopPage {
        pub sets: Vec<ShopSet>,
        pub sold: Vec<ShopItem>,
        pub shown: Vec<String>,
        pub selection: Vec<String>,
        pub owed: Vec<String>,
        pub total: i64,
        pub remove: bool,
        pub can_buy: bool,
        pub action: ShopAction,
    }
    pub struct ShopSample {
        pub id:String,
        pub price:i64,
    }
    pub struct ShopOutfit {
        pub items:Vec<String>,
        pub filter:String,
        pub sorted:bool,
        pub chat:bool,
    }
    pub struct ShopFitting {
        pub outfit:ShopOutfit,
        pub prior:Option<ShopOutfit>,
        pub scene:String,
    }
    pub struct ShopOrder {
        pub several:bool,
        pub left:i64,
        pub missing:i64,
    }
    pub struct ShopView {
        pub held: Vec<String>,
        pub worn: String,
        pub store: bool,
        pub spends: bool,
        pub filter: String,
        pub scene: String,
        pub sorted: bool,
        pub saved: Vec<String>,
        pub selection: Vec<String>,
    }
}

const SETS: [(&str, &str, &[&str]); 4] = [
    ("Orbit", "orbit", &["d:orbit", "np:orbit"]),
    ("Sakura", "sakura", &["d:lotus", "ne:sakura"]),
    ("Aurora", "aurora", &["d:aurora-ring", "pe:aurora"]),
    ("Crystal Valley", "crystal-valley", &["d:crystal-valley", "np:crystal-valley", "fr:crystal-valley"]),
];
const LEAD: [&str; 6] = ["d:orbit", "d:lotus", "ne:prism", "d:saturn", "d:aurora-ring", "np:galaxy"];

calls! {
    now {
        /// What is for sale, in the order shown, and what the selection would cost. Each piece is agreed to separately.
        pub fn shop_page(view: ShopView) -> ShopPage {
            page(view, None)
        }
        /// A catalog supplied by a preview or test may omit kinds or add sample pieces.
        /// It only affects display. Checkout always checks the real catalog and price.
        pub fn shop_sample(view: ShopView, offers: Vec<ShopSample>) -> ShopPage {
            page(view, Some(offers))
        }
        pub fn shop_saved_pieces(raw: &str, change: Option<&str>) -> Vec<String> {
            let mut seen = HashSet::new();
            let mut ids: Vec<String> = raw.split(',').filter(|id| !id.is_empty() && seen.insert(*id)).map(Into::into).collect();
            if let Some(id) = change {
                if let Some(index) = ids.iter().position(|it| it == id) {
                    ids.remove(index);
                } else if !id.is_empty() && !id.contains(',') {
                    ids.push(id.into())
                }
            }
            ids
        }
        /// Write the ordered list in the same format read by the account's `shop_saved` part.
        pub fn shop_toggle_saved(raw: &str, piece: &str) -> String {
            shop_saved_pieces(raw, Some(piece)).join(",")
        }
        pub fn shop_order(total: i64, count: u32, balance: i64) -> ShopOrder {
            let left = balance.saturating_sub(total);
            ShopOrder { several: count > 1, left, missing: left.saturating_neg().max(0) }
        }
        /// The first set remembers the previous outfit. Trying another set retains that starting point.
        pub fn shop_fitting(state: ShopFitting, action: &str, id: &str, available: Vec<String>) -> ShopFitting {
            fitting(state, action, id, &available)
        }
        /// The same balance before a device opens its core, for the first frame.
        pub fn shop_saved(kept: &str) -> ShopBalance {
            let kept=Json::read(kept).unwrap_or_default();
            ShopBalance::from_kept(|key|kept.get_str(key).unwrap_or_default())
        }
        pub fn shop_updated(balance: ShopBalance, frame: &str) -> ShopBalance {
            let mut balance=balance;
            if let Some(said)=Json::read(frame) { balance.hear(&said) }
            balance
        }
        /// What is unlocked at this level, and the result of making one of those choices.
        pub fn shop_level(input: ShopLevelInput) -> Option<ShopLevel> {
            let ShopLevelInput { item, held, worn, choices, store, spends, key, value } = input;
            let (kind,id) = item.split_once(':')?;
            let piece = worn::find(Kind::ALL.into_iter().find(|it|it.key()==kind)?,id)?;
            let profile = profile(worn,choices);
            let level = piece.level_for(&held);
            let mut picked = profile.picked(piece);
            let options = piece.choices.iter().map(|choice|level >= choice.from).collect();
            if let Some(key) = key {
                let value = value?;
                let index = piece.choices.iter().position(|ch|ch.key == key && ch.from <= level && ch.options.contains(&value))?;
                picked[index] = value.into();
            }
            let next_price = (level > 0).then(||piece.price_after(level)).flatten();
            let purchase = (!store && spends && !piece.is_retired && next_price.is_some()).then(||piece.item_of_level(level+1));
            let worn = worn::find(piece.kind,profile.worn().of(piece.kind)) == Some(piece);
            let wear_as = piece.worn_as(level.max(1),&picked);
            Some(ShopLevel {level,top:piece.top_level(),next_price,purchase,picked,options,worn,wear_as})
        }
        /// Puts on these pieces at their owned levels. A preview shows the first level of an unowned piece.
        pub fn shop_look(worn: &str, choices: &str, held: Vec<String>, items: Vec<String>, preview: bool, remove: bool) -> Option<String> {
            let profile = profile(worn, choices);
            let mut look = profile.worn();
            for item in items {
                let it = worn::sold().find(|p| p.item() == item)?;
                let id = if it.is_open_to(&held) {
                    if remove { String::new() } else { profile.worn_as(it, &held) }
                } else if preview {
                    it.worn_as(1, &it.choices.iter().map(|ch| ch.options[0].into()).collect::<Vec<_>>())
                } else { return None };
                look = look.with(it.kind, &id);
            }
            Some(look.to_json().to_string())
        }
        /// The level of a piece being worn rises only when the account actually owns it.
        pub fn shop_new_levels(worn: &str, choices: &str, before: Vec<String>, held: Vec<String>) -> Option<String> {
            let profile = profile(worn, choices);
            let mut look = profile.worn();
            for kind in Kind::ALL {
                if let Some(it) = worn::find(kind, look.of(kind))
                    && !it.levels.is_empty() && it.level_for(&held) > it.level_for(&before) {
                    look = look.with(kind, &profile.worn_as(it, &held));
                }
            }
            (look != profile.worn()).then(|| look.to_json().to_string())
        }
    }
    turn {
        /// Begins with the balance, receipts and gifts in doubt kept for this account.
        pub fn shop_begin(core: &mut Core, store: bool, spends: bool, hub: &str) {
            let balance = ShopBalance::load(core);
            core.money.gifts = Gifts::load(core);
            core.money.shop = Shop { started: true, balance, me: core.me.clone(), store, spends, elsewhere: elsewhere(hub), ..Shop::default() };
        }
        /// What was said on the hub. On another official relay, the first relay alone counts the account's Stardust.
        pub fn shop_heard(core: &mut Core, hub: &str, frame: &str) {
            let Some(said) = Json::read(frame) else { return };
            if core.me != core.money.shop.me { return }
            core.money.shop.elsewhere = elsewhere(hub);
            match said.get_str("dir") {
                Some("hello" | "souls") if core.money.shop.elsewhere => refresh(core),
                Some("souls-gifts") if core.money.shop.elsewhere => {},
                Some("souls" | "hello" | "souls-gifts" | "shop-buy") => take(core, &said),
                _ => {}
            }
        }
        pub fn shop_account(core: &mut Core, owner: &str) {
            if core.me == owner && core.money.shop.me != owner {
                if !core.money.shop.me.is_empty() {
                    core.money.shop.balance = ShopBalance::empty();
                }
                core.money.shop.me = owner.into();
                core.money.shop.asked = None;
                core.money.shop.asking = false;
                core.money.shop.busy = false;
                core.money.gifts = Gifts::load(core);
            }
        }
        pub fn shop_refresh(core: &mut Core, hub: &str) {
            core.money.shop.elsewhere = elsewhere(hub);
            refresh(core);
        }
        pub fn shop_take_gifts(core: &mut Core) -> Vec<ShopGift> {
            let all = std::mem::take(&mut core.money.shop.balance.gifts);
            let ids: Vec<_> = all.iter().filter_map(|it| it.id.as_deref()).collect();
            if !ids.is_empty() && core.me == core.money.shop.me { outside::seen(core, ids); }
            all
        }
        pub fn shop_showcase(core: &mut Core, number: u32, badge: &str) {
            let me = core.me.clone();
            if me != core.money.shop.me || (!badge.is_empty() && !core.money.shop.balance.special.iter().any(|b| b == badge)) {
                return to_app(number)(core, Err((MoneyNo::Changed, String::new())));
            }
            core.money.shop.balance.showcase = badge.into();
            core.keep("me_showcase", badge.into());
            crate::me::holdings_changed(core);
            outside::showcase(core, badge, move |core, answer| directory_answer(core, number, &me, answer));
        }
        /// Buys just the item and level the person agreed to, at the price they saw.
        pub fn shop_buy(core: &mut Core, number: u32, item: &str, price: i64, owner: &str, own: Option<&str>, chain: bool) {
            let it = &core.money.shop;
            let no = |core: &mut Core, why| to_app(number)(core, Err((why, String::new())));
            if owner.is_empty() || owner != core.me || it.me != owner || own != core.money.wallet.own.as_deref() ||
                chain != it.balance.chain.is_some() || !it.agreed(item, price) {
                return no(core, MoneyNo::Changed);
            }
            if it.busy { return no(core, MoneyNo::Busy) }
            core.money.shop.busy = true;
            let me = core.me.clone();
            if chain {
                spending::spend(core, number, What::Piece(item.into()), price, Box::new(move |core, did| {
                    if core.me != me || core.money.shop.me != me { return to_app(number)(core, Err((MoneyNo::Changed, String::new()))) }
                    core.money.shop.busy = false;
                    to_app(number)(core, did);
                }));
            } else {
                outside::buy(core, item, move |core, answer| {
                    if core.money.shop.me == me { core.money.shop.busy = false }
                    directory_answer(core, number, &me, answer);
                });
            }
        }
    }
    watch {
        pub fn shop_balance(core: &Core) -> ShopBalance {
            if core.me == core.money.shop.me { core.money.shop.balance.clone() } else { ShopBalance::empty() }
        }
    }
}

fn elsewhere(hub: &str) -> bool {
    official(hub).is_some_and(|it| !it.is_home())
}

fn profile(worn: &str, choices: &str) -> Profile {
    let choices = Json::read(choices).unwrap_or(Json::Null);
    Profile::new("", "", |name| {
        if name == "me_cosmetics" {
            worn.into()
        } else {
            name.strip_prefix("me_choice_").and_then(|id| choices.get_str(id)).unwrap_or_default().into()
        }
    })
}

fn label(id: &str) -> String {
    let id = id.split_once(':').map_or(id, |(_, id)| id);
    if id == "one-bit" {
        return "1-Bit".into();
    }
    id.split('-')
        .map(|word| {
            let mut name = word.to_owned();
            if let Some(first) = name.get_mut(..1) {
                first.make_ascii_uppercase()
            }
            name
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn sold(held: &[String]) -> impl Iterator<Item = &'static Piece> {
    worn::sold().filter(|it| it.pack.is_none_or(|pack| held.iter().any(|p| p == pack)))
}

fn fitting(mut state: ShopFitting, action: &str, id: &str, sold: &[String]) -> ShopFitting {
    fn kind(id: &str) -> &str {
        id.split_once(':').map_or("", |it| it.0)
    }
    let visible = |it: &str| sold.iter().any(|v| v == it);
    let exists = |scene: &str| SETS.iter().find(|(_, name, all)| *name == scene && all.iter().all(|it| visible(it)));
    if exists(&state.scene).is_none() {
        state.scene.clear();
        state.prior = None;
    }
    state.outfit.items.retain(|it| visible(it));
    match action {
        "browse" => {
            state.scene.clear();
            state.prior = None;
            state.outfit.filter = id.into();
        }
        "set" if id == state.scene => {
            if let Some(before) = state.prior.take() {
                state.outfit = before
            }
            state.scene.clear();
        }
        "set" => {
            if let Some((_, _, all)) = exists(id) {
                if state.prior.is_none() {
                    state.prior = Some(state.outfit.clone());
                }
                state.scene = id.into();
                state.outfit.filter = "all".into();
                state.outfit.sorted = false;
                state.outfit.items = sold.iter().filter(|it| all.contains(&it.as_str())).cloned().collect();
                if state.outfit.items.iter().any(|it| kind(it) == "pe") {
                    state.outfit.chat = false;
                }
            }
        }
        "piece" if visible(id) => {
            let items = &mut state.outfit.items;
            if let Some(i) = items.iter().position(|it| it == id) {
                items.remove(i);
            } else {
                if let Some(it) = items.iter_mut().find(|it| kind(it) == kind(id)) {
                    *it = id.into()
                } else {
                    items.push(id.into())
                }
                if matches!(kind(id), "pe" | "fr") {
                    state.outfit.chat = false
                }
            }
        }
        "shuffle" => {
            state.scene.clear();
            state.prior = None;
            let kinds: Vec<_> = if state.outfit.items.is_empty() { vec!["d", "np"] } else { state.outfit.items.iter().map(|v| kind(v)).collect() };
            let changes = kinds
                .into_iter()
                .filter_map(|k| {
                    let pool: Vec<_> = sold.iter().filter(|it| kind(it) == k && !state.outfit.items.contains(*it)).collect();
                    if pool.is_empty() {
                        return None;
                    }
                    Some(pool[u32::from_le_bytes(crate::crypto::random::<4>()) as usize % pool.len()].clone())
                })
                .collect::<Vec<_>>();
            for choice in changes {
                if let Some(it) = state.outfit.items.iter_mut().find(|it| kind(it) == kind(&choice)) {
                    *it = choice
                } else {
                    state.outfit.items.push(choice)
                }
            }
        }
        _ => {}
    }
    state
}
fn shop_action(owned: bool, wearing: bool, spends: bool) -> ShopAction {
    match (owned, wearing, spends) {
        (true, true, _) => ShopAction::TakeOff,
        (true, false, _) => ShopAction::PutOn,
        (false, _, true) => ShopAction::Review,
        _ => ShopAction::Preview,
    }
}

fn page(view: ShopView, offers: Option<Vec<ShopSample>>) -> ShopPage {
    let look = Json::read(&view.worn).and_then(|it| Worn::read(&it)).unwrap_or_default();
    let buys = !view.store && view.spends;
    let mut sold: Vec<_> = sold(&view.held)
        .filter(|_| !view.store)
        .map(|it| {
            let level = it.level_for(&view.held);
            let next = (buys && level > 0 && level < it.top_level()).then_some(level + 1);
            let worn = worn::find(it.kind, look.of(it.kind)) == Some(it);
            let button = match () {
                _ if worn && next.is_some() => ShopButton::LevelUp,
                _ if worn => ShopButton::Worn,
                _ if level > 0 => ShopButton::PutOn,
                _ if buys => ShopButton::Buy,
                _ => ShopButton::None,
            };
            ShopItem {
                id: it.item(),
                price: it.price.unwrap_or_default(),
                level,
                next,
                next_price: next.and_then(|_| it.price_after(level)),
                worn,
                button,
            }
        })
        .collect();
    if let Some(offers) = offers
        && !view.store
    {
        sold.retain(|it| offers.iter().any(|offer| offer.id == it.id));
        for offer in offers {
            if sold.iter().any(|it| it.id == offer.id) {
                continue;
            }
            let owned = view.held.contains(&offer.id);
            let button = if owned {
                ShopButton::PutOn
            } else if buys {
                ShopButton::Buy
            } else {
                ShopButton::None
            };
            sold.push(ShopItem { id: offer.id, price: offer.price, level: i64::from(owned), next: None, next_price: None, worn: false, button });
        }
    }
    let get = |id: &str| sold.iter().find(|it| it.id == id);
    let sets: Vec<_> = SETS
        .iter()
        .filter(|(_, _, ids)| ids.iter().all(|id| get(id).is_some()))
        .map(|(name, scene, ids)| ShopSet { name: (*name).into(), scene: (*scene).into(), items: ids.iter().map(|id| (*id).into()).collect() })
        .collect();
    let set = sets.iter().find(|it| it.scene == view.scene);
    let include = |it: &&ShopItem| match (set, view.filter.as_str()) {
        (Some(set), _) => set.items.contains(&it.id),
        (_, "yours") => it.level > 0,
        (_, "saved") => view.saved.contains(&it.id),
        (_, "all") => true,
        (_, kind) => it.id.split_once(':').is_some_and(|(key, _)| key == kind),
    };
    let mut shown: Vec<_> = sold.iter().filter(include).collect();
    if view.sorted {
        shown.sort_by_cached_key(|it| (it.price, label(&it.id)));
    } else if set.is_none() && matches!(view.filter.as_str(), "all" | "d") {
        shown.sort_by_key(|it| LEAD.iter().position(|id| *id == it.id).unwrap_or(LEAD.len()));
    }
    let shown = shown.into_iter().map(|it| it.id.clone()).collect();
    let mut seen = HashSet::new();
    let items: Vec<_> = view.selection.iter().filter_map(|id| get(id)).filter(|it| seen.insert(it.id.split_once(':').map(|(k, _)| k))).collect();
    let selection = items.iter().map(|it| it.id.clone()).collect();
    let owed: Vec<_> = items.iter().filter(|it| it.level == 0).map(|it| it.id.clone()).collect();
    let total = items.iter().filter(|it| it.level == 0).map(|it| it.price).sum();
    let remove = !items.is_empty() && items.iter().all(|it| it.worn);
    let can_buy = buys && total > 0;
    let action =
        if items.is_empty() || items.len() != view.selection.len() { ShopAction::Preview } else { shop_action(owed.is_empty(), remove, can_buy) };
    ShopPage { sets, sold, shown, selection, owed, total, remove, can_buy, action }
}

pub struct Shop {
    pub(crate) started: bool,
    pub balance: ShopBalance,
    pub me: String,
    pub spends: bool,
    store: bool,
    busy: bool,
    elsewhere: bool,
    asking: bool,
    asked: Option<i64>,
}

impl Default for Shop {
    fn default() -> Self {
        Self {
            started: false,
            balance: ShopBalance::empty(),
            me: String::new(),
            spends: false,
            store: false,
            busy: false,
            elsewhere: false,
            asking: false,
            asked: None,
        }
    }
}

impl Shop {
    fn agreed(&self, item: &str, price: i64) -> bool {
        let held = &self.balance.held;
        !self.store
            && self.spends
            && price > 0
            && self.balance.count >= price
            && sold(held).any(|it| {
                let level = it.level_for(held);
                let cost = if level == 0 { it.price } else { it.price_after(level) };
                cost == Some(price) && it.item_of_level(level + 1) == item
            })
    }
}

pub(super) fn count(core: &mut Core, n: i64) {
    core.money.shop.balance.count = n;
    core.keep("me_souls", n.to_string());
}

pub(super) fn refresh(core: &mut Core) {
    let me = core.me.clone();
    let now = core.now;
    let it = &mut core.money.shop;
    if it.me != me || me.is_empty() {
        return;
    }
    if !it.elsewhere {
        return outside::ask_balance(core);
    }
    if it.asking || it.asked.is_some_and(|at| now.saturating_sub(at) < MINUTE) {
        return;
    }
    it.asked = Some(now);
    it.asking = true;
    let mut ask = Request::account();
    ask.time = now;
    outside::ask(
        core,
        Ask::Relay(ask),
        None,
        Box::new(move |core, answer| {
            if me != core.me || me != core.money.shop.me {
                return;
            }
            core.money.shop.asking = false;
            if let Ok(said) = answer
                && core.money.shop.elsewhere
            {
                take(core, &said)
            }
        }),
    );
}

fn directory_answer(core: &mut Core, number: u32, me: &str, answer: Option<String>) {
    if core.me != me || core.money.shop.me != me {
        return to_app(number)(core, Err((MoneyNo::Changed, String::new())));
    }
    let Some(said) = answer.as_deref().and_then(Json::read) else { return to_app(number)(core, Err((MoneyNo::Silent, String::new()))) };
    // The directory also sends the souls frame along its regular path. A different
    // official hub cannot replace the account balance read from the box.
    if said.get_str("dir") != Some("souls") || !core.money.shop.elsewhere {
        take(core, &said);
    }
    let did = if said.get("ok").and_then(Json::bool) == Some(false)
        || (said.get_str("dir") == Some("shop-buy") && said.get("ok").and_then(Json::bool) != Some(true))
    {
        let code = said.get_str("err").unwrap_or("refused");
        if code == "chain" {
            refresh(core);
        }
        Err((MoneyNo::Stardust, code.into()))
    } else {
        Ok(String::new())
    };
    to_app(number)(core, did);
}

fn take(core: &mut Core, said: &Json) {
    let balance = &mut core.money.shop.balance;
    balance.hear(said);
    let changes = balance.kept();
    for (name, value) in changes {
        if matches!(name, "me_owned" | "me_special" | "me_packs" | "me_showcase") && core.kept(name) != value {
            crate::me::holdings_changed(core);
        }
        core.keep(name, value);
    }
}

impl ShopBalance {
    fn empty() -> Self {
        Self {
            count: 0,
            special: vec![],
            showcase: String::new(),
            packs: vec![],
            owned: vec![],
            held: vec![],
            locked: String::new(),
            chain: None,
            gifts: vec![],
        }
    }
    fn load(core: &Core) -> Self {
        Self::from_kept(|key| core.kept(key))
    }
    fn from_kept<'a>(kept: impl Fn(&str) -> &'a str) -> Self {
        let list = |key| kept(key).split(',').filter(|it| !it.is_empty()).map(str::to_owned).collect();
        let mut it = Self {
            count: crate::text::units::integer(kept("me_souls")).unwrap_or_default(),
            special: list("me_special"),
            showcase: kept("me_showcase").into(),
            packs: list("me_packs"),
            owned: list("me_owned"),
            locked: kept("me_locked").into(),
            chain: Json::read(kept("me_chain")).and_then(|it| OnChain::read(&it)),
            ..Self::empty()
        };
        it.held();
        it
    }
    fn kept(&self) -> [(&'static str, String); 7] {
        [
            ("me_souls", self.count.to_string()),
            ("me_special", self.special.join(",")),
            ("me_showcase", self.showcase.clone()),
            ("me_packs", self.packs.join(",")),
            ("me_owned", self.owned.join(",")),
            ("me_locked", self.locked.clone()),
            ("me_chain", self.chain.as_ref().map(|it| it.write().to_string()).unwrap_or_default()),
        ]
    }
    fn held(&mut self) {
        let mut seen = HashSet::new();
        self.held = self.special.iter().chain(&self.packs).chain(&self.owned).filter(|id| seen.insert(*id)).cloned().collect();
    }
    fn hear(&mut self, said: &Json) {
        let list = |key| said.get(key).and_then(Json::list);
        let ids = |all: &[Json]| {
            all.iter().filter_map(Json::str).filter(|id| id.len() <= 128 && !id.contains(',')).take(4096).map(str::to_owned).collect::<Vec<_>>()
        };
        if let Some(n) = said.get("n").or_else(|| said.get("souls")).and_then(Json::int) {
            self.count = n
        }
        let dir = said.get_str("dir");
        if dir == Some("shop-buy") && said.get("ok").and_then(Json::bool) != Some(true) {
            return;
        }
        if let Some(all) = list("owned") {
            self.owned = ids(all)
        }
        if dir == Some("shop-buy") {
            self.held();
            return;
        }
        if let Some(all) = list("special") {
            self.special = ids(all);
            self.showcase = said.get_str("show").unwrap_or_default().into();
        }
        if let Some(all) = list("packs") {
            let mut had: HashSet<_> = self.packs.iter().cloned().collect();
            for name in ids(all) {
                if self.packs.len() >= 4096 {
                    break;
                }
                if (1..=32).contains(&name.len())
                    && name.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
                    && had.insert(name.clone())
                {
                    self.packs.push(name);
                }
            }
        }
        self.held();
        if !matches!(dir, Some("souls-gifts" | "hello")) {
            self.locked = said.get("locked").and_then(crate::me::rules::locked_gift).map(crate::me::rules::profile_gift_record).unwrap_or_default();
            self.chain = said.get("chain").and_then(OnChain::read);
        }
        let mut have: HashSet<_> = self.gifts.iter().filter_map(|it| it.id.clone()).collect();
        let mut add = |one: &Json, away: bool| {
            let id = one.get_str(if away { "g" } else { "gift" });
            let count = one.get(if away { "souls" } else { "got" }).and_then(Json::int).unwrap_or_default();
            let badge = one.get_str("badge").filter(|s| !s.is_empty());
            if (count == 0 && badge.is_none()) || (away && id.is_none()) || self.gifts.len() >= 4000 || id.is_some_and(|s| !have.insert(s.into())) {
                return;
            }
            self.gifts.push(ShopGift {
                id: id.map(Into::into),
                count,
                why: one.get_str("why").unwrap_or_default().trim().into(),
                badge: badge.map(Into::into),
                away,
            });
        };
        if dir == Some("souls-gifts") {
            for one in list("list").unwrap_or_default() {
                add(one, true)
            }
        } else if dir == Some("souls") {
            add(said, false)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::running::tests::Device;

    #[test]
    fn released_balance_reader_keeps_saved_counts() {
        for (saved, expected) in [(" 1200 ", 1200), ("0x100", 256), ("", 0)] {
            let mut device = Device::new([("me_souls", saved)]);
            device.turn(|core| shop_begin(core, false, true, ""));
            assert_eq!(shop_balance(&device.core).count, expected);
        }
    }

    #[test]
    fn released_balance_writer_keeps_the_locked_gift_record() {
        // Recorded with LockedSouls.from(...).toJson() in 0.16.6.
        let mut device = Device::new([]);
        device.turn(|core| shop_begin(core, false, true, ""));
        for (gift, expected) in [
            (
                r#"{"n":1050,"since":"2026-01-15","list":[{"n":1000,"why":"welcome"},{"n":50,"until":"friend"}]}"#,
                r#"{"n":1050,"list":[{"n":1000,"why":"welcome","until":"grown"},{"n":50,"why":"","until":"friend","friend":""}],"since":"2026-01-15","age":30}"#,
            ),
            (
                r#"{"n":10,"list":[{"n":10,"why":"joined","until":"friend","friend":"alex"}],"age":20,"phoneSince":"2026-04-08"}"#,
                r#"{"n":10,"list":[{"n":10,"why":"joined","until":"friend","friend":"alex"}],"phoneSince":"2026-04-08","age":20}"#,
            ),
            ("null", ""),
        ] {
            let frame = format!(r#"{{"dir":"souls","locked":{gift}}}"#);
            device.turn(|core| shop_heard(core, "", &frame));
            assert_eq!(device.kept("me_locked"), expected);
            assert_eq!(shop_balance(&device.core).locked, expected);
        }
    }

    #[test]
    fn only_the_next_level_at_its_price_can_be_bought() {
        let mut it = Shop { spends: true, ..Shop::default() };
        it.balance.held = vec!["d:orbit".into(), "d:orbit-3".into()];
        it.balance.count = 5000;
        assert!(it.agreed("d:orbit-2", 500));
        assert!(!it.agreed("d:orbit-2", 499));
        assert!(!it.agreed("d:orbit-3", 1000));
        it.store = true;
        assert!(!it.agreed("d:orbit-2", 500));
        it.store = false;
        it.spends = false;
        assert!(!it.agreed("d:orbit-2", 500));
        it.spends = true;
        it.balance.count = 499;
        assert!(!it.agreed("d:orbit-2", 500));
        assert_eq!(
            shop_new_levels(r#"{"d":"orbit-1-prismatic"}"#, "{}", vec!["d:orbit".into()], vec!["d:orbit".into(), "d:orbit-2".into()]).as_deref(),
            Some(r#"{"d":"orbit-2-prismatic"}"#)
        );
    }

    #[test]
    fn packs_accumulate_but_owned_is_whole_and_one_gift_is_shown_once() {
        let mut it = Device::new([("me_souls", "40"), ("me_owned", "d:orbit"), ("me_packs", "old"), ("me_special", "alpha")]);
        it.turn(|core| shop_begin(core, false, true, ""));
        assert_eq!(shop_balance(&it.core).count, 40);
        let more = r#"{"dir":"souls","n":50,"packs":["new","bad!","new"],"owned":["d:lotus"],"got":10,"gift":"b"}"#;
        for _ in 0..2 {
            it.turn(|core| shop_heard(core, "", more));
        }
        let balance = shop_balance(&it.core);
        assert_eq!(balance.held, ["alpha", "old", "new", "d:lotus"]);
        assert_eq!(balance.gifts.len(), 1);
        assert_eq!(it.kept("me_packs"), "old,new");
        assert_eq!(it.kept("me_owned"), "d:lotus");
        assert_eq!(it.kept("me_souls"), "50");
    }
}

#[cfg(test)]
mod fitting_tests {
    use super::*;
    fn view(held: &[&str], worn: &str, filter: &str) -> ShopView {
        ShopView {
            held: held.iter().map(|it| (*it).into()).collect(),
            worn: worn.into(),
            store: false,
            spends: true,
            filter: filter.into(),
            scene: String::new(),
            sorted: false,
            saved: Vec::new(),
            selection: Vec::new(),
        }
    }

    #[test]
    fn empty_stock_recovers_and_sample_items_remain_available_by_id() {
        let empty = shop_sample(view(&[], "{}", "all"), vec![]);
        assert!(empty.shown.is_empty() && empty.sets.is_empty() && empty.sold.is_empty());
        let stock = || vec![ShopSample { id: "ne:prism".into(), price: 500 }, ShopSample { id: "ne:test-aurora".into(), price: 500 }];
        assert!(shop_sample(view(&[], "{}", "fr"), stock()).shown.is_empty());
        let names = shop_sample(view(&[], "{}", "ne"), stock());
        assert_eq!(names.shown, ["ne:prism", "ne:test-aurora"]);
        assert_eq!(names.sold[1].button, ShopButton::Buy);
        let owned = shop_sample(view(&["ne:test-aurora"], "{}", "yours"), stock());
        assert_eq!(owned.shown, ["ne:test-aurora"]);
        assert_eq!(owned.sold[1].button, ShopButton::PutOn);
    }

    #[test]
    fn orbit_button_tracks_ownership_wear_and_the_current_level_price() {
        let orbit = |held: &[&str], worn: &str| shop_page(view(held, worn, "d")).sold.into_iter().find(|it| it.id == "d:orbit").unwrap();
        let first = orbit(&[], "{}");
        assert_eq!((first.button, first.price), (ShopButton::Buy, 2500));
        let base = ["d:orbit"];
        assert_eq!(orbit(&base, "{}").button, ShopButton::PutOn);
        let wearing = orbit(&base, r#"{"d":"orbit-1-prismatic"}"#);
        assert_eq!((wearing.button, wearing.next, wearing.next_price), (ShopButton::LevelUp, Some(2), Some(500)));
        assert_eq!(shop_order(wearing.next_price.unwrap(), 1, 400).missing, 100);
        let newer = orbit(&["d:orbit", "d:orbit-2"], r#"{"d":"orbit-2-prismatic"}"#);
        assert_eq!((newer.level, newer.next, newer.next_price), (2, Some(3), Some(1000)));
    }

    #[test]
    fn fitting_button_matches_the_old_room() {
        let rows = Json::read(include_str!("../../vectors/shop_action_v1.json")).unwrap();
        for row in rows.list().unwrap() {
            let values = row.list().unwrap();
            let action = shop_action(values[0].bool().unwrap(), values[1].bool().unwrap(), values[2].bool().unwrap());
            let label = match action {
                ShopAction::TakeOff => "Take off",
                ShopAction::PutOn => "Put on",
                ShopAction::Review => "Review",
                ShopAction::Preview => "Preview only",
            };
            assert_eq!(Some(label), values[4].str());
            assert_eq!(Some(action != ShopAction::Preview), values[3].bool());
        }
    }
    #[test]
    fn recorded_saved_piece_writes_match_the_account_key() {
        let rows = Json::read(include_str!("../../vectors/shop_saved_v9.json")).unwrap();
        for row in rows.list().unwrap() {
            let r = row.list().unwrap();
            let storage = crate::account::shared_parts::part_store("shop_saved", r[0].str().unwrap_or_default());
            assert_eq!(storage.keys, [r[3].str().unwrap()]);
            assert_eq!(shop_toggle_saved(r[1].str().unwrap(), r[2].str().unwrap()), r[4].str().unwrap());
        }
    }
    #[test]
    fn saved_pieces_stay_in_the_order_chosen() {
        let all = Json::read(include_str!("../../vectors/market_device_v1.json")).unwrap();
        for row in all.list().unwrap() {
            let r = row.list().unwrap();
            if r[0].str() == Some("saved") {
                assert_eq!(shop_saved_pieces(r[1].str().unwrap(), r[2].str()).join(","), r[3].str().unwrap());
            }
        }
    }
    #[test]
    fn a_set_and_its_undo_preserve_the_old_filter() {
        let before = ShopFitting {
            outfit: ShopOutfit { items: vec!["d:lotus".into()], filter: "yours".into(), sorted: true, chat: true },
            scene: String::new(),
            prior: None,
        };
        let sold = vec!["d:orbit".into(), "np:orbit".into(), "d:lotus".into()];
        let now = fitting(before.clone(), "set", "orbit", &sold);
        assert_eq!(now.outfit.items, ["d:orbit", "np:orbit"]);
        assert_eq!(fitting(now, "set", "orbit", &sold), before);
        assert_eq!(shop_order(700, 2, 400).missing, 300);
    }
}
