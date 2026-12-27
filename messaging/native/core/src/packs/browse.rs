//! The shelves of plugins and the actions on their cards. Results refer to positions so an installed copy and a
//! listing from another developer with the very same id can be drawn side by side.
use super::market::is_newer;
use super::shelf::{PluginArea, PluginGroup};
use crate::{calls, names, wire};
use std::collections::{HashMap, HashSet};

names! {
    pub enum ShelfSource { BuiltIn, Store, Dev, Stuck, Listing }
    pub enum ShelfAction { None, ChooseCircle, Open, Enable, Connect, Install, AgreeDev, Remove, Disable, Disconnect }
    pub enum ListingProblem { NoTexts, NewerApp }
}

wire! {
    /// A store copy or a checked listing. Version and developer are those of the checked package where available.
    pub struct ShelfCopy {
        pub id: String,
        pub developer: Option<String>,
        pub version: String,
        pub newer_app: bool,
    }
    pub struct ShelfUpdate {
        pub installed: u32,
        pub listing: u32,
    }
    pub struct ShelfOffers {
        pub updates: Vec<ShelfUpdate>,
        pub changed: Vec<u32>,
        pub offered: Vec<u32>,
    }
    pub struct ShelfItem {
        pub id: String,
        pub source: ShelfSource,
        pub group: PluginGroup,
        pub area: PluginArea,
        pub circle: bool,
        pub device: bool,
        pub on: bool,
    }
    pub struct PluginShelves {
        pub every: Vec<u32>,
        pub added: Vec<u32>,
        pub stopped: Vec<u32>,
        pub store: Vec<u32>,
        pub dev: Vec<u32>,
        pub circles: Vec<u32>,
        pub featured: Vec<u32>,
        pub groups: Vec<PluginGroup>,
        pub selected: Option<String>,
        pub found: Vec<u32>,
        pub personal: Vec<u32>,
        pub for_circles: Vec<u32>,
        /// The sections of Added, restricted to hits in the same order.
        pub on_device: Vec<u32>,
        pub not_running: Vec<u32>,
        pub submitted: Vec<u32>,
        pub picks: Vec<u32>,
        pub mine: Vec<u32>,
        pub discover: Vec<u32>,
    }
    /// What may be done from the plugin's page or its card.
    pub struct ShelfActions {
        pub show_add: bool,
        pub show_remove: bool,
        pub add: ShelfAction,
        pub remove: ShelfAction,
        pub report: bool,
        pub added: bool,
    }
    /// What this device has of a listing, including the previous developer for the replacement warning.
    pub struct ShelfStatus<'a> {
        pub no_texts: bool,
        pub sorts: Option<bool>,
        pub installed: bool,
        pub developer: Option<&'a str>,
        pub listed_by: Option<&'a str>,
        pub problem: Option<&'a str>,
        pub dev_problem: Option<&'a str>,
    }
    pub struct ShelfDetail {
        pub added: bool,
        pub paused: bool,
        pub no_texts: bool,
        pub updates: bool,
        pub reviewed: bool,
        pub taken_from: Option<String>,
    }
    pub struct ShelfPageControls {
        pub tools: bool,
        pub preview: bool,
        pub reviewed: bool,
        pub switchable: bool,
        pub settings: bool,
        pub describe: bool,
        pub labels: Vec<u32>,
    }
    pub struct ShelfShot {
        pub key: String,
        pub done: bool,
        pub available: bool,
    }
    pub struct ShelfShots {
        pub forget: Vec<String>,
        pub request: Vec<String>,
        pub shown: Vec<String>,
        pub pending: u32,
    }
    pub struct ShelfRegistry {
        pub visible: Vec<u32>,
        pub stopped: Vec<u32>,
    }
    pub struct ShelfConsent {
        pub reaches: Vec<u32>,
        pub adds: Vec<u32>,
        pub ask: bool,
    }
    pub struct ShelfLink {
        pub id: String,
        pub listing: bool,
        pub name: String,
        pub page: Option<String>,
        pub settings: Vec<String>,
    }
}

use ShelfSource::*;

impl ShelfItem {
    fn circles(&self) -> bool {
        self.source == BuiltIn && self.circle
    }

    fn added(&self) -> bool {
        !matches!(self.source, Stuck | Listing) && self.on && !self.circle_only()
    }

    fn circle_only(&self) -> bool {
        self.circle && !self.device
    }

    fn store(&self) -> bool {
        matches!(self.source, Stuck | Listing | Store)
    }

    fn on_shelf(&self, shelf: Option<&str>) -> bool {
        match shelf {
            None => true,
            Some("added") => self.added() || self.source == Stuck,
            Some("circles") => self.circles(),
            Some("store") => self.store(),
            Some("dev") => self.source == Dev,
            Some(name) => PluginGroup::named(name) == Some(self.group),
        }
    }
}

// A copy without a known author always requires a replacement warning.
fn changed_developer(before: Option<&str>, after: Option<&str>) -> bool {
    before.is_none() || before != after
}

fn offers(installed: &[ShelfCopy], listings: &[ShelfCopy], dev: &[String], store_allowed: bool) -> ShelfOffers {
    let index: HashMap<_, _> = listings.iter().zip(0..).map(|(it, at)| (&it.id, (at, it))).collect();
    let mut updates = Vec::new();
    let mut changed = Vec::new();
    let mut hidden: HashSet<_> = dev.iter().collect();
    for (it, at) in installed.iter().zip(0..) {
        let Some(&(listing, pack)) = index.get(&it.id) else { continue };
        if changed_developer(it.developer.as_deref(), pack.developer.as_deref()) {
            changed.push(listing);
            continue;
        }
        hidden.insert(&it.id);
        if !pack.newer_app && is_newer(&pack.version, &it.version) {
            updates.push(ShelfUpdate { installed: at, listing });
        }
    }
    let offered = listings.iter().zip(0..).filter_map(|(it, at)| (store_allowed && !hidden.contains(&it.id)).then_some(at)).collect();
    ShelfOffers { updates, changed, offered }
}

fn featured(market: bool, app_store: bool) -> [&'static str; 3] {
    if !market {
        ["translate", "codes", "spam"]
    } else if app_store {
        ["watch", "soundboard", "captions"]
    } else {
        ["humancheck", "voicechanger", "discordcloner"]
    }
}

fn shelves(
    items: &[ShelfItem],
    market: bool,
    app_store: bool,
    store_allowed: bool,
    head: bool,
    selected: Option<String>,
    matches: Option<Vec<u32>>,
) -> PluginShelves {
    let every: Vec<u32> = items.iter().zip(0..).filter_map(|(it, at)| (!market || !it.area.in_settings()).then_some(at)).collect();
    let get = |at: u32| &items[at as usize];
    let all = |keep: fn(&ShelfItem) -> bool| every.iter().copied().filter(|at| keep(get(*at))).collect::<Vec<_>>();
    let added = all(ShelfItem::added);
    let stopped = all(|it| it.source == Stuck);
    let store = all(ShelfItem::store);
    let dev = all(|it| it.source == Dev);
    let circles = all(ShelfItem::circles);
    let groups = PluginGroup::ALL.iter().copied().filter(|group| every.iter().any(|at| get(*at).group == *group)).collect();
    let featured: Vec<_> = featured(market, app_store)
        .into_iter()
        .filter_map(|id| every.iter().copied().find(|at| get(*at).source == BuiltIn && get(*at).id == id))
        .collect();
    let selected = selected.filter(|name| match name.as_str() {
        "store" => store_allowed,
        "dev" => !head || !dev.is_empty(),
        "circles" => !circles.is_empty(),
        _ => true,
    });
    let picks: Vec<_> = featured.iter().copied().filter(|at| selected.is_none() && matches.is_none() && !get(*at).circles()).collect();
    let matches = matches.map(|hits| hits.into_iter().collect::<HashSet<_>>());
    let mut found = Vec::new();
    let mut on_device = Vec::new();
    let mut not_running = Vec::new();
    let mut personal = Vec::new();
    let mut for_circles = Vec::new();
    let mut submitted = Vec::new();
    let mut mine = Vec::new();
    let mut discover = Vec::new();
    for &at in &every {
        let it = get(at);
        if !it.circles() && it.source != Stuck {
            if it.added() { mine.push(at) } else { discover.push(at) }
        }
        if !it.on_shelf(selected.as_deref()) || matches.as_ref().is_some_and(|hits| !hits.contains(&at)) {
            continue;
        }
        found.push(at);
        if it.source == Stuck {
            not_running.push(at);
        } else if !it.circles() {
            on_device.push(at);
        }
        if it.store() {
            submitted.push(at);
        } else if it.circles() {
            for_circles.push(at);
        } else if !picks.contains(&at) {
            personal.push(at);
        }
    }
    mine.extend_from_slice(&stopped);
    PluginShelves {
        every,
        added,
        stopped,
        store,
        dev,
        circles,
        featured,
        groups,
        selected,
        found,
        personal,
        for_circles,
        on_device,
        not_running,
        submitted,
        picks,
        mine,
        discover,
    }
}

calls! {
    now {
        /// Installed entries on the Marketplace omit features already in Settings.
        pub fn plugin_market_registry(areas: Vec<PluginArea>, running: Vec<bool>) -> ShelfRegistry {
            let visible = areas.iter().enumerate().filter_map(|(i,a)| (!a.in_settings()).then_some(i as u32)).collect();
            let stopped = running.iter().enumerate().filter_map(|(i,&on)| (!on).then_some(i as u32)).collect();
            ShelfRegistry { visible, stopped }
        }
        pub fn plugin_disconnect(state: Option<&str>, enabling: bool) -> bool {
            !enabling && matches!(state, Some("ready" | "signingIn"))
        }
        pub fn plugin_support_mail(address: &str) -> bool { super::names::email_like(address) }
        pub fn plugin_reviewed(source: ShelfSource) -> bool { matches!(source, Listing | Store) }
        pub fn plugin_page_controls(source: ShelfSource, added: bool, available: bool, blocked: bool, settings: bool, fields: Vec<&str>) -> ShelfPageControls {
            let labels = fields.into_iter().enumerate()
                .filter_map(|(i,kind)| (source == Listing && kind != "heading").then_some(i as u32)).collect();
            ShelfPageControls {
                tools: added && source == Store, preview: matches!(source, BuiltIn | Dev), reviewed: plugin_reviewed(source),
                switchable: added || (available && !blocked), settings: added && settings && source != Stuck,
                describe: !added || !settings, labels,
            }
        }
        /// Ask once per name, retaining in-flight requests on version changes.
        /// A duplicate name can still appear twice in the strip.
        pub fn plugin_shots(wanted: Vec<String>, held: Vec<ShelfShot>) -> ShelfShots {
            let mut request = vec![];
            let mut shown = vec![];
            let mut pending = 0;
            for key in &wanted {
                match held.iter().find(|s| s.key == *key) {
                    Some(s) if s.available => shown.push(key.clone()),
                    Some(s) if s.done => (),
                    existing => {
                        pending += 1;
                        if existing.is_none() && !request.contains(key) { request.push(key.clone()); }
                    }
                }
            }
            let forget = held.into_iter().filter_map(|s| (!wanted.contains(&s.key)).then_some(s.key)).collect();
            ShelfShots { forget, request, shown, pending }
        }
        pub fn plugin_shot_accept(key: &str, bytes: &[u8], wanted: Vec<&str>) -> bool {
            wanted.contains(&key) && super::installed::hash(bytes) == key
        }
        /// Newer copies, replacements by a different developer and the listings to draw after installed copies.
        pub fn plugin_offers(installed: Vec<ShelfCopy>, listings: Vec<ShelfCopy>, dev: Vec<String>, store_allowed: bool) -> ShelfOffers {
            offers(&installed, &listings, &dev, store_allowed)
        }
        /// The lists and headings to show, in order. Matches, when present, are the positions found by search.
        pub fn plugin_shelves(
            items: Vec<ShelfItem>, market: bool, app_store: bool, store_allowed: bool, head: bool, selected: Option<String>, matches: Option<Vec<u32>>,
        ) -> PluginShelves {
            shelves(&items, market, app_store, store_allowed, head, selected, matches)
        }
        /// The featured names before looking at which of them are installed here.
        pub fn plugin_featured(app_store: bool) -> Vec<String> {
            featured(true, app_store).into_iter().map(Into::into).collect()
        }
        /// The sections of the marketplace. The open Updates page stays when the last update finishes.
        pub fn plugin_tabs(
            updates: bool, reading_updates: bool, store_allowed: bool, dev_mode: bool, dev_allowed: bool, admin: bool, signer: bool,
        ) -> Vec<String> {
            let mut names = vec!["discover", "added"];
            if updates || reading_updates {
                names.push("updates");
            }
            if store_allowed {
                names.extend(["submit", "mine"]);
                if dev_mode && dev_allowed {
                    names.push("dev");
                }
                if admin && signer {
                    names.push("review");
                }
            }
            names.into_iter().map(Into::into).collect()
        }
        /// Which of two pages with the same id to open, or where a named setting was found.
        pub fn plugin_link(items: Vec<ShelfLink>, id: Option<&str>, listing: bool, seek: Option<&str>) -> Option<u32> {
            let each = || items.iter().zip(0_u32..);
            let asked = each().filter(|(it, _)| Some(it.id.as_str()) == id).min_by_key(|(it, _)| it.listing != listing);
            let Some(seek) = seek else { return asked.map(|(_, at)| at) };
            let query = seek.to_lowercase();
            let named = |it: &ShelfLink| it.name.to_lowercase() == query || it.page.as_deref().unwrap_or_default().to_lowercase() == query;
            let holds = |it: &ShelfLink| it.settings.iter().any(|s| s.to_lowercase() == query);
            asked.filter(|(it, _)| named(it) || holds(it))
                .or_else(|| each().find(|(it, _)| named(it)))
                .or_else(|| each().find(|(it, _)| holds(it)))
                .map(|(_, at)| at)
        }
        /// Why a listing can't be installed here, before anything is asked of the person.
        pub fn plugin_listing_problem(texts: bool, mobile: bool, sorts: bool, newer_app: bool) -> Option<ListingProblem> {
            if !texts && !mobile && sorts { Some(ListingProblem::NoTexts) } else { newer_app.then_some(ListingProblem::NewerApp) }
        }
        /// What to do with a press. A signed-in connection asks before disconnecting.
        pub fn plugin_actions(item: ShelfItem, available: bool, blocked: bool, network: bool, signed_in: bool, agreed: bool) -> ShelfActions {
            use ShelfAction as Do;
            let add = match item.source {
                Stuck => Do::None,
                _ if !available || blocked => Do::None,
                _ if item.circle_only() => Do::ChooseCircle,
                _ if network && item.on => Do::Open,
                _ if network => Do::Connect,
                Listing => Do::Install,
                Dev if !agreed => Do::AgreeDev,
                _ => Do::Enable,
            };
            let remove = match item.source {
                Store | Stuck => Do::Remove,
                Listing => Do::None,
                _ if network && signed_in => Do::Disconnect,
                _ => Do::Disable,
            };
            ShelfActions {
                add, remove, report: item.store(), added: item.added(),
                show_add: !item.added() && add != Do::None,
                show_remove: item.added() || item.source == Stuck,
            }
        }
        /// The same membership and replacement rules as the shelves and store offers.
        pub fn plugin_detail(item: ShelfItem, status: ShelfStatus) -> ShelfDetail {
            let ShelfStatus { no_texts, sorts, installed, developer, listed_by, problem, dev_problem } = status;
            let replacing = item.source == Listing && installed && changed_developer(developer, listed_by);
            ShelfDetail {
                added: item.added(),
                paused: match item.source {
                    Store => problem == Some("paused"),
                    Dev => dev_problem == Some("paused"),
                    _ => false,
                },
                no_texts: no_texts && sorts != Some(false),
                updates: matches!(item.source, Store | Stuck),
                reviewed: plugin_reviewed(item.source),
                taken_from: replacing.then(|| developer.unwrap_or_default().to_owned()),
            }
        }
        /// The positions of new consent lines, as shown on this device. Only unchanged permissions can update quietly.
        pub fn plugin_consent(reaches: Vec<String>, adds: Vec<String>, previous: Vec<String>) -> ShelfConsent {
            let had: HashSet<_> = previous.into_iter().collect();
            let new = |lines: Vec<String>| lines.into_iter().zip(0..).filter_map(|(line, at)| (!had.contains(&line)).then_some(at)).collect::<Vec<_>>();
            let (reaches, adds) = (new(reaches), new(adds));
            ShelfConsent { ask: !reaches.is_empty() || !adds.is_empty(), reaches, adds }
        }
        /// After a consent sheet closes, the approved file belongs to the installation it was shown for.
        pub fn plugin_approval(accepted: bool, same_store: bool, before: Option<&str>, installed: Option<&str>) -> bool {
            accepted && same_store && before == installed
        }
    }
}
