//! The marketplace as a device knows it: the plugins that others made, each only once its package was looked at here, the
//! newer versions of what is installed, and what became of what this person sent in themselves.
//!
//! A listing is what checked out: the relay's list says only which package is whose, and what is shown is in the package.
use super::format::{Asked, Does, Pack, read};
use super::installed::{Installed, One, hash};
use super::names::{app_version, version};
use super::review::{Approval, is_teams};
use crate::json;
use crate::json::{Json, Map};
use crate::time::{HOUR, MINUTE};
use std::collections::{BTreeMap, HashMap, HashSet};

/// How many listings are looked at, the newest first.
const LOOKED_AT: usize = 200;
/// How long after the app starts the marketplace is asked, how often from then on, and how old what it said may be when
/// somebody opens it.
pub const FIRST: i64 = 8_000;
pub const EVERY: i64 = 6 * HOUR;
pub(super) const FRESH: i64 = 10 * MINUTE;
/// Why a pack that came with an account's list will never be added here.
const FOR_GOOD: [&str; 4] = ["revoked", "not_here", "developer_changed", "id_installed"];

/// A line of the relay's list.
#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    pub id: String,
    pub version: String,
    pub sha256: String,
    pub approval: Approval,
    pub listed_at: Option<i64>,
    pub updated_at: i64,
}

impl Entry {
    pub(super) fn read(it: &Json) -> Option<Self> {
        let text = |name| it.get(name).and_then(Json::str).map(str::to_owned);
        let number = |name| it.get(name).and_then(Json::whole);
        Some(Self {
            id: text("id")?,
            version: text("version")?,
            sha256: text("sha256")?,
            approval: Approval::read(it.get("approval")?)?,
            listed_at: number("listedAt"),
            updated_at: number("updatedAt").unwrap_or(0),
        })
    }
    /// Whether it says that somebody who is believed approved what it names.
    fn is_ours(&self, packs: &Installed) -> bool {
        self.approval.is_for(&self.id, &self.version, &self.sha256) && self.approval.is_by(&packs.trusted)
    }
    fn is_withdrawn(&self, packs: &Installed) -> bool {
        packs.is_revoked(&self.id, &self.sha256)
    }
}

/// A plugin of the list that holds, and its package once that was looked at.
#[derive(Clone, Debug)]
pub struct Listing {
    pub entry: Entry,
    pub pack: Option<Pack>,
    is_waiting: bool,
}

/// What to do about a pack that another device of the account has.
#[derive(Clone, Debug, PartialEq)]
pub enum Fetch {
    Never,
    Later,
    /// Install the package of that hash.
    Now(String),
}

#[derive(Default)]
pub struct Market {
    /// The relay's list as it came, and its mark.
    list: Option<Map>,
    mark: Option<String>,
    pub(super) shelf: Vec<Listing>,
    /// Why nothing is on it: `unreachable`, `off`, or `untrusted` where nothing in it was signed by whom this app believes.
    pub problem: Option<&'static str>,
    /// When it was last asked.
    asked: Option<i64>,
    /// The packages that couldn't be installed, how often, and when to try again.
    failed: HashMap<String, (u32, i64)>,
}

pub(super) fn is_newer(pack: &str, than: &str) -> bool {
    version(pack).zip(version(than)).is_some_and(|(pack, than)| pack > than)
}

impl Market {
    /// Begins with the list that was kept.
    pub fn open(kept: Option<&Json>) -> Self {
        let list = kept.and_then(|it| it.get("catalog")?.map().cloned());
        let mark = kept.and_then(|it| it.get_str("etag").map(Into::into)).filter(|_| list.is_some());
        Self { list, mark, ..Self::default() }
    }
    pub fn to_keep(&self) -> Option<String> {
        Some(json!({ "etag": self.mark.clone(), "catalog": Json::Map(self.list.clone()?) }).to_string())
    }
    /// The mark of the list that is here, to be asked only for a newer one.
    pub fn mark(&self) -> Option<&str> {
        self.mark.as_deref()
    }

    /// Whether it is time to ask: `is_opened` where somebody opens it, or else by the clock.
    pub fn is_due(&self, now: i64, is_opened: bool) -> bool {
        self.asked.is_none_or(|asked| now - asked >= if is_opened { FRESH } else { EVERY })
    }

    /// What came of asking for the list: a new one and its mark, none where it is the same, or the code of why not. What
    /// was withdrawn is asked for next, and then the listings are looked at ([`Market::look`]).
    pub fn listed(&mut self, got: Result<Option<(Map, Option<String>)>, &str>, now: i64) {
        self.asked = Some(now);
        self.problem = match got {
            Ok(new) => {
                if let Some((list, mark)) = new {
                    (self.list, self.mark) = (Some(list), mark);
                }
                None
            }
            Err("off") => {
                self.shelf.clear();
                Some("off")
            }
            Err(_) => self.list.is_none().then_some("unreachable"),
        };
    }

    fn entries(&self) -> Vec<Entry> {
        let lines = self.list.as_ref().and_then(|list| list.get("plugins")?.list()).unwrap_or_default();
        lines.iter().filter_map(Entry::read).collect()
    }
    /// Whether anything in the list is a wallet's word: the team is to be known before it is looked at.
    pub fn needs_team(&self) -> bool {
        let lines = self.list.as_ref().and_then(|list| list.get("plugins")?.list()).unwrap_or_default();
        let team = |line: &Json| line.get("approval").is_some_and(is_teams);
        if lines.len() <= LOOKED_AT {
            return lines.iter().any(team);
        }
        let mut ordered: Vec<_> = lines.iter().collect();
        ordered.sort_by_key(|line| std::cmp::Reverse(line.get("updatedAt").and_then(Json::whole).unwrap_or_default()));
        ordered.into_iter().take(LOOKED_AT).any(team)
    }

    /// Goes through the list. The hashes of the packages to fetch are given back, each to be given to [`Market::take`]:
    /// only those that hold are worth it, so a relay can't have a device read what nobody approved.
    pub fn look(&mut self, packs: &Installed) -> Vec<String> {
        // Keep the public set of missing hashes in its canonical order. A live
        // download queue takes the priority order from look_with directly.
        let mut hashes = self.look_with(packs, |entry| entry.approval.is_signed(), |_, _| {});
        hashes.sort();
        hashes
    }

    pub(super) fn look_with(
        &mut self,
        packs: &Installed,
        mut signed: impl FnMut(&Entry) -> bool,
        mut omit: impl FnMut(&Entry, &'static str),
    ) -> Vec<String> {
        if self.problem == Some("off") {
            return Vec::new();
        }
        let mut entries = self.entries();
        entries.sort_by_key(|entry| std::cmp::Reverse(entry.updated_at));
        entries.truncate(LOOKED_AT);
        let is_any = entries.iter().any(|entry| !(entry.is_ours(packs) && entry.is_withdrawn(packs)));
        entries.retain(|entry| {
            let why = if !entry.approval.is_for(&entry.id, &entry.version, &entry.sha256) {
                "bad_approval"
            } else if !entry.approval.is_by(&packs.trusted) {
                "untrusted_key"
            } else if entry.is_withdrawn(packs) {
                "revoked"
            } else if !signed(entry) {
                "bad_approval"
            } else {
                return true;
            };
            omit(entry, why);
            false
        });
        if is_any && entries.is_empty() && self.problem.is_none() {
            self.problem = Some("untrusted");
        }
        let mut had = std::mem::take(&mut self.shelf);
        for entry in entries {
            let is_same = |had: &Entry| (&had.id, &had.version, &had.sha256) == (&entry.id, &entry.version, &entry.sha256);
            let at = had.iter().position(|one| one.pack.is_some() && is_same(&one.entry));
            let pack = at.and_then(|at| had.swap_remove(at).pack);
            self.shelf.push(Listing { is_waiting: pack.is_none(), entry, pack });
        }
        let mut asked = HashSet::new();
        self.shelf.iter().filter(|one| one.is_waiting && asked.insert(&one.entry.sha256)).map(|one| one.entry.sha256.clone()).collect()
    }

    /// Takes a package that was asked for, or that it couldn't be had. True where it is on the shelf now and worth keeping.
    pub fn take(&mut self, sha256: &str, package: Option<&[u8]>) -> bool {
        let pack = package.filter(|package| hash(package) == sha256).and_then(|package| read(package, Asked::default()).pack);
        let mut is_kept = false;
        for one in self.shelf.iter_mut().filter(|one| one.is_waiting && one.entry.sha256 == sha256) {
            one.is_waiting = false;
            one.pack = pack.clone().filter(|pack| (&pack.id, &pack.version) == (&one.entry.id, &one.entry.version));
            is_kept |= one.pack.is_some();
        }
        is_kept
    }
    /// How many packages are still to come.
    pub fn waiting(&self) -> usize {
        self.shelf.iter().filter(|one| one.is_waiting).count()
    }

    /// What is on the shelf, the newest first.
    pub fn listings(&self) -> impl Iterator<Item = (&Entry, &Pack)> {
        self.shelf.iter().filter_map(|one| Some((&one.entry, one.pack.as_ref()?)))
    }
    pub fn listing(&self, id: &str) -> Option<(&Entry, &Pack)> {
        self.listings().find(|(_, pack)| pack.id == id)
    }
    /// The version of a plugin that the relay has as the one to install.
    pub fn version_of(&self, id: &str) -> Option<String> {
        self.entries().into_iter().find(|entry| entry.id == id).map(|entry| entry.version)
    }

    /// The installed packs that there is a newer version of, by whoever made the one that is here. One that needs a newer app
    /// waits for that.
    pub fn updates<'a>(&'a self, packs: &'a Installed) -> Vec<(&'a One, &'a Entry)> {
        let of = |one: &'a One| {
            let (entry, pack) = self.listing(&one.id)?;
            let is_one = !needs_newer_app(pack, &packs.here.app) && is_newer(&pack.version, &one.version);
            (is_one && is_same_developer(one, pack)).then_some((one, entry))
        };
        packs.store.iter().filter_map(of).collect()
    }
    /// Whether the listing of a pack that is here is by somebody else, or nobody can tell: a new plugin, and no update.
    pub fn is_anothers(&self, id: &str, packs: &Installed) -> bool {
        packs.stored(id).zip(self.listing(id)).is_some_and(|(one, (_, pack))| !is_same_developer(one, pack))
    }

    /// What to do about a pack that the account's list of switches has on ([`crate::sign_ins::switches::Do::Fetch`]). One that the
    /// person has to agree to on each device is never added so.
    pub fn fetch(&self, id: &str, wanted: Option<&str>, packs: &Installed, now: i64) -> Fetch {
        if !packs.here.has_store || packs.stored(id).is_some() {
            return Fetch::Never;
        }
        let Some((entry, pack)) = self.listing(id) else {
            // A list that no longer has it was changed on purpose.
            return if self.list.is_some() && self.version_of(id).is_none() { Fetch::Never } else { Fetch::Later };
        };
        let is_older = wanted.and_then(version).is_some_and(|wanted| version(&pack.version) < Some(wanted));
        match self.failed.get(&entry.sha256) {
            _ if pack.asks_for_all() => Fetch::Never,
            _ if needs_newer_app(pack, &packs.here.app) || is_older => Fetch::Later,
            _ if matches!(pack.does, Does::Effects(_)) => Fetch::Never,
            Some((_, after)) if *after > now => Fetch::Later,
            _ => Fetch::Now(entry.sha256.clone()),
        }
    }
    /// How installing one so ended. True where nothing is left to be done about it.
    pub fn fetched(&mut self, sha256: &str, ended: Result<(), &str>, now: i64) -> bool {
        match ended {
            Err(code) if !FOR_GOOD.contains(&code) => {
                let (times, after) = self.failed.entry(sha256.into()).or_default();
                *after = now + (MINUTE << *times);
                *times = (*times + 1).min(5);
                false
            }
            Err(_) => true,
            Ok(()) => {
                self.failed.remove(sha256);
                true
            }
        }
    }
}

/// Whether a pack is for a later version of the app than this.
pub fn needs_newer_app(pack: &Pack, app: &str) -> bool {
    let needs = pack.json.get_str("minApp").and_then(version);
    needs.zip(app_version(app)).is_some_and(|(needs, app)| needs > app)
}
fn is_same_developer(one: &One, pack: &Pack) -> bool {
    one.developer.is_some() && one.developer == pack.developer
}

/// What became of something the person sent in.
#[derive(Clone, Debug, PartialEq)]
pub struct News {
    /// `changes_requested`, `listed`, `approved` for one that the person lists when they like, `rejected`, or `unlisted`
    /// where the reviewers took it off.
    pub what: &'static str,
    pub plugin: String,
    pub name: String,
    pub version: String,
}

/// What the person sent in, as it was last heard of.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Own {
    /// How each submission stood, and whether each plugin was listed.
    seen: BTreeMap<String, String>,
    plugins: BTreeMap<String, String>,
}

impl Own {
    pub fn open(kept: Option<&Json>) -> Self {
        let Some(it) = kept.filter(|it| it.get("v").is_some_and(Json::is_one)) else { return Self::default() };
        let texts = |name| {
            let all = it.get(name).map(Json::members).unwrap_or_default().iter();
            all.filter_map(|(id, is)| Some((id.clone(), is.str()?.into()))).collect()
        };
        Self { seen: texts("seen"), plugins: texts("plugins") }
    }
    pub fn to_keep(&self) -> String {
        let texts = |all: &BTreeMap<String, String>| Json::Map(Map(all.iter().map(|(id, is)| (id.clone(), is.clone().into())).collect()));
        json!({ "v": 1, "seen": texts(&self.seen), "plugins": texts(&self.plugins) }).to_string()
    }

    /// Whether there is anything to hear of: what waits for a reviewer or for changes, or a plugin that is listed.
    pub fn is_wanted(&self) -> bool {
        let waits = |is: &String| matches!(is.as_str(), "submitted" | "in_review" | "changes_requested");
        self.seen.values().any(waits) || self.plugins.values().any(|is| is == "listed")
    }
    /// Something was sent in just now.
    pub fn sent(&mut self, submission: &str, status: &str) {
        self.seen.insert(submission.into(), status.into());
    }

    /// Takes in what the relay says of all of it, and gives back what is new. The first time nothing is.
    pub fn hear(&mut self, said: &Map) -> Vec<News> {
        fn text<'a>(it: &'a Json, name: &str) -> &'a str {
            it.get_str(name).unwrap_or_default()
        }
        let part = |name| said.get(name).and_then(Json::list).unwrap_or_default().iter().filter(|it| it.map().is_some());
        let was = std::mem::take(self);
        let mut news = Vec::new();
        for it in part("submissions") {
            let (id, is) = (text(it, "sid"), it.get_str("status").unwrap_or("submitted"));
            self.seen.insert(id.into(), is.into());
            let is_listed = it.get_str("listing").map_or(it.get_str("list").is_none_or(|when| when == "now"), |is| is == "listed");
            let what = match is {
                _ if was.seen.get(id).is_none_or(|was| was == is) => continue,
                "changes_requested" => "changes_requested",
                "approved" if is_listed => "listed",
                "approved" => "approved",
                "rejected" => "rejected",
                _ => continue,
            };
            news.push(News { what, plugin: text(it, "plugin").into(), name: text(it, "name").into(), version: text(it, "version").into() });
        }
        for it in part("plugins") {
            let (id, is) = (text(it, "id"), it.get_str("listing").unwrap_or("none"));
            self.plugins.insert(id.into(), is.into());
            if was.plugins.get(id).is_some_and(|was| was == "listed") && is == "unlisted" && text(it, "by") == "admin" {
                let name = part("submissions").find(|it| text(it, "plugin") == id).map_or(id, |it| text(it, "name"));
                news.push(News { what: "unlisted", plugin: id.into(), name: name.into(), version: String::new() });
            }
        }
        news
    }
}
