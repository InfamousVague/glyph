//! What the devices of an account keep the same for whoever asks for it on each of them: unfinished messages, reminders, which
//! texts are shown, which chats of other apps are, and the settings of packs. Each is a record of rows in a slot of the
//! account's ([`crate::account`]), which the account's own lines are in too: those are passed on as they are.
use super::format::Kind;
use super::installed::Installed;
use crate::account::rows::{Row, Rows, same};
use crate::crypto::sha256;
use crate::files::hex;
use crate::json;
use crate::json::{Json, Map};
use crate::text::units;
use crate::time::DAY;

/// What the names of the account's own lines begin with.
const OWN: &str = "own:";
/// The most an unfinished message may be, and all of them together, in bytes.
pub const DRAFT: usize = 8192;
const DRAFTS: usize = 97_000;

/// What is kept the same, by the number of its slot. The numbers are every version's.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Topic {
    Connections,
    Preferences,
    Reminders,
    Filters,
    Drafts,
    Packs,
}

/// Why a record is not taken, and nothing is written.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Not {
    /// The relay had one before and has lost it.
    Lost,
    Unreadable,
    Full,
}

#[rustfmt::skip]
const PREFERENCES: [&str; 9] = [
    "plugin_translate_to", "plugin_translate_known", "plugin_translate_auto", "plugin_replies_suggest", "plugin_replies_smart",
    "plugin_replies_nudge", "plugin_quiet_hours", "plugin_quiet_everyone", "plugin_quiet_kinds",
];
#[rustfmt::skip]
const FILTERS: [&str; 19] = [
    "filter_debt", "filter_political", "filter_sales", "filter_scams", "filter_reminders", "filter_food", "filter_deliveries",
    "filter_appointments", "filter_notices", "filter_spam", "filter_codes", "filter_other", "plugin_spam_level", "plugin_spam_mute",
    "plugin_spam_groups", "plugin_spam_networks", "plugin_spam_codes_lenient", "plugin_spam_short_lenient", "plugin_spam_strong_double",
];

impl Topic {
    /// The choices that are kept the same as they are; nobody else's are read or changed.
    pub fn choices(self) -> &'static [&'static str] {
        match self {
            Self::Preferences => &PREFERENCES,
            Self::Filters => &FILTERS,
            _ => &[],
        }
    }
    /// Whether a value may be that choice's.
    pub fn takes(self, choice: &str, value: &str) -> bool {
        let is_language = |text: &str| matches!(text.len(), 1..=32) && text.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_' || c == b'-');
        self.choices().contains(&choice)
            && match choice {
                "plugin_spam_level" => matches!(value, "relaxed" | "balanced" | "strict" | "strictest"),
                "plugin_translate_to" => value.is_empty() || is_language(value),
                "plugin_translate_known" => value.is_empty() || value.len() <= 2048 && value.split('\n').all(is_language),
                _ => value == "on" || value == "off",
            }
    }
}

/// A name that says nothing of what it is for, and is another for every account.
pub fn hidden_name(account: &str, service: &str, user: &str, of: Option<&str>) -> String {
    let all = Json::List(vec![account.into(), service.into(), user.into(), of.map(str::to_owned).into()]);
    hex(&sha256(all.to_string().as_bytes())[..16])
}

/// An unfinished message.
#[derive(Clone, Debug, PartialEq)]
pub struct Draft {
    pub id: String,
    pub text: String,
    pub until: i64,
    /// Which change of it this is, and the device that made it.
    pub n: i64,
    pub device: String,
}

/// One topic as a device has it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Document {
    rows: Rows,
    /// What was here when it was last looked at: only what is another since is a change of the person's.
    seen: Map,
    pub is_pending: bool,
    /// The life of the relay's record that this has met. One of another life has lost what was in it.
    epoch: Option<String>,
}

fn is_ours(name: &str) -> bool {
    !name.starts_with(OWN)
}

impl Document {
    /// None for what can't be read, which is not to be written over.
    pub fn read(kept: &str) -> Option<Self> {
        let mut all = Self::default();
        if kept.is_empty() {
            return Some(all);
        }
        let it = Json::read(kept)?;
        all.take(it.map()?).ok()?;
        all.seen = it.get("observed")?.map()?.clone();
        all.is_pending = it.get("pending") == Some(&Json::Bool(true));
        all.epoch = match it.get("accepted") {
            None | Some(Json::Null) => None,
            Some(value) => Some(value.text()?.into_owned()),
        };
        Some(all)
    }
    pub fn to_keep(&self) -> String {
        let mut it = self.rows.record();
        it.set("observed", self.seen.clone());
        it.set("pending", self.is_pending);
        it.set("accepted", self.epoch.clone());
        Json::Map(it).to_string()
    }

    pub fn value(&self, name: &str) -> Option<&Json> {
        self.rows.get(name).map(Row::value).filter(|value| !value.is_null())
    }
    pub fn names(&self) -> impl Iterator<Item = &str> {
        self.rows.iter().map(|(name, _)| name)
    }

    /// Gives a line a value; null takes it away.
    pub fn edit(&mut self, name: &str, value: &Json, device: &str) {
        let had = self.rows.get(name);
        if had.is_none_or(|had| !same(had.value(), value)) {
            let row = Row::after(had, value, device);
            self.rows.put(name, row);
            self.is_pending = true;
        }
    }

    /// Looks at what is `here`: what is another than before was changed by the person. What is seen the first time is only what
    /// was here before anybody was asked, and changes nothing on another device. Whether anything is to be kept.
    ///
    /// A reminder that is not here any more was taken away; anything else that isn't may come back. One that another device
    /// keeps (`is_others`) is that device's.
    pub fn look(&mut self, topic: Topic, here: &Map, device: &str, is_others: impl Fn(&str) -> bool) -> bool {
        let is_reminders = topic == Topic::Reminders;
        let mut any = false;
        for (name, value) in &here.0 {
            let had = self.seen.get(name);
            if had.is_some_and(|had| same(had, value)) || had.is_none() && is_reminders && is_others(name) {
                continue;
            }
            let is_first = had.is_none() && !is_reminders;
            any = true;
            self.seen.set(name, value.clone());
            let row = self.rows.get(name);
            if topic == Topic::Connections && row.is_some_and(|row| row.value().is_null()) {
                continue;
            }
            // What else another version keeps in a line stays in it.
            let mut whole = value.clone();
            if let (Some(Json::Map(had)), Json::Map(new)) = (row.map(Row::value), value) {
                let mut had = had.clone();
                new.0.iter().for_each(|(key, one)| had.set(key, one.clone()));
                whole = had.into();
            }
            if !is_first {
                self.edit(name, &whole, device);
            } else if row.is_none() {
                self.rows.seed(name, &whole, device);
                self.is_pending = true;
            }
        }
        if is_reminders {
            let gone: Vec<_> = self.seen.0.iter().map(|(name, _)| name.clone()).filter(|name| here.get(name).is_none()).collect();
            for name in &gone {
                self.seen.remove(name);
                self.edit(name, &Json::Null, device);
            }
            any |= !gone.is_empty();
        }
        any
    }
    /// What is here once the lines were followed, which nobody changed.
    pub fn followed(&mut self, here: &Map) {
        here.0.iter().for_each(|(name, value)| self.seen.set(name, value.clone()));
    }

    /// Takes in the rows of a record that aren't the account's own.
    fn take(&mut self, record: &Map) -> Result<(), Not> {
        let mut record = record.clone();
        if let Some((_, Json::Map(items))) = record.0.iter_mut().find(|(name, _)| name == "items") {
            items.0.retain(|(name, _)| is_ours(name));
        }
        self.rows.join(&record.into()).then_some(()).ok_or(Not::Unreadable)
    }

    /// Whether the relay's record, of that revision and life of it, has lost what was in the one that was met before.
    pub fn has_lost(&self, revision: &str, epoch: &str) -> bool {
        self.epoch.as_ref().is_some_and(|own| revision == "0" || own != epoch)
    }

    /// Takes in the relay's record, of that revision and life of it. What is to be written in its place, or none where it says
    /// the same.
    pub fn meet(&mut self, topic: Topic, read: &Map, revision: &str, epoch: &str, now: i64) -> Result<Option<Map>, Not> {
        if self.has_lost(revision, epoch) {
            return Err(Not::Lost);
        }
        self.take(read)?;
        if topic == Topic::Drafts {
            drop_ended(&mut self.rows, now);
        }
        let had = read.get("items");
        let mut items: Map = Map(had.map(Json::members).unwrap_or_default().iter().filter(|(name, _)| !is_ours(name)).cloned().collect());
        let has_any = self.rows.iter().next().is_some() || topic == Topic::Drafts && revision != "0";
        items.0.extend(self.rows.iter().map(|(name, row)| (name.into(), row.json())));
        let items = Json::Map(items);
        self.is_pending = has_any && had.is_none_or(|had| !same(had, &items));
        if revision != "0" {
            self.epoch = Some(epoch.into());
        }
        if !self.is_pending {
            return Ok(None);
        }
        let next = whole(read, items);
        let is_full = topic == Topic::Drafts && Json::Map(next.clone()).to_string().len() > DRAFTS;
        if is_full { Err(Not::Full) } else { Ok(Some(next)) }
    }
    /// The relay has that record now. What was changed meanwhile is still to be written.
    pub fn written(&mut self, record: &Map, epoch: &str) {
        self.epoch = Some(epoch.into());
        let items = record.get("items");
        self.is_pending = self.rows.iter().any(|(name, row)| items.and_then(|items| items.get(name)) != Some(&row.json()));
    }

    /// The relay's record with what the `copy` at another relay has newer of every line, the account's own too, and what is
    /// here. For when the person asks for a lost record to be mended.
    pub fn mend(&self, topic: Topic, copy: Option<&Map>, read: &Map, now: i64) -> Result<Map, Not> {
        let mut rows = self.rows.clone();
        for record in copy.into_iter().chain([read]) {
            rows.join(&record.clone().into()).then_some(()).ok_or(Not::Unreadable)?;
        }
        if topic == Topic::Drafts {
            drop_ended(&mut rows, now);
        }
        let items = rows.iter().map(|(name, row)| (name.to_owned(), row.json())).collect();
        Ok(whole(read, Json::Map(Map(items))))
    }
    /// The mended record is the relay's now.
    pub fn mended(&mut self, record: &Map, epoch: &str) -> Result<(), Not> {
        self.take(record)?;
        self.written(record, epoch);
        Ok(())
    }

    /// The choices to be made here.
    pub fn choices(&self, topic: Topic) -> Vec<(&str, &str)> {
        let all = self.rows.iter().filter_map(|(name, row)| Some((name, row.value().str()?)));
        all.filter(|(name, value)| topic.takes(name, value)).collect()
    }

    /// The reminders in spaces: those that are over or were taken away, and those of other devices with when they end.
    pub fn reminders(&self, device: &str, now: i64) -> (Vec<&str>, Vec<(&str, i64)>) {
        let (mut over, mut others) = (Vec::new(), Vec::new());
        for (name, row) in self.rows.iter().filter(|(name, _)| name.starts_with("space:") && units::length(name) <= 512) {
            match row.value() {
                Json::Null => over.push(name),
                Json::Int(_) if row.device() == device => {}
                Json::Int(until) if *until > now => others.push((name, *until)),
                Json::Int(_) => over.push(name),
                _ => {}
            }
        }
        (over, others)
    }

    /// Whether the chats of a workspace are kept here, and whether it is hidden, where that was said of this very one: a line
    /// is of a `network` and of an account at it (`parent`).
    pub fn workspace(&self, name: &str, network: &str, parent: &str) -> (Option<bool>, Option<bool>) {
        let it = self.value(name).filter(|it| it.get_str("network") == Some(network) && it.get_str("parent") == Some(parent));
        let said = |key| it?.get(key)?.bool();
        (said("enabled"), said("hidden"))
    }

    /// The connections in the order the person gave them; those that have none are not in it.
    pub fn order(&self) -> Vec<&str> {
        let mut all: Vec<&str> = Vec::new();
        for name in self.value("order").and_then(Json::list).unwrap_or_default().iter().filter_map(Json::str) {
            if self.value(name).and_then(Json::map).is_some() && !all.contains(&name) {
                all.push(name);
            }
        }
        all
    }
    pub fn move_first(&mut self, name: &str, device: &str) {
        if self.value(name).and_then(Json::map).is_some() {
            let others = self.order().into_iter().filter(|other| *other != name);
            let order: Vec<_> = [name].into_iter().chain(others).map(str::to_owned).collect();
            self.edit("order", &order.into(), device);
        }
    }
    pub fn rename(&mut self, name: &str, label: &str, device: &str) {
        if let Some(Json::Map(it)) = self.value(name) {
            let mut it = it.clone();
            it.set("alias", Some(label_of(label)).filter(|label| !label.is_empty()));
            self.edit(name, &it.into(), device);
        }
    }
    /// Forgets a connection on every device, or tells of the one that is `here` again.
    pub fn list(&mut self, name: &str, here: Option<&Json>, device: &str) {
        if self.rows.get(name).is_none() {
            return;
        }
        let order = self.order();
        if here.is_none() && order.contains(&name) {
            let order: Vec<_> = order.into_iter().filter(|other| *other != name).map(str::to_owned).collect();
            self.edit("order", &order.into(), device);
        }
        self.edit(name, here.unwrap_or(&Json::Null), device);
    }

    /// The unfinished messages, the one that was changed last first. Those of a chat have names that begin with
    /// [`hidden_name`] of it.
    pub fn drafts(&self, now: i64) -> Vec<Draft> {
        let draft = |(id, row): (&str, &Row)| {
            let (text, until) = (row.value().get("text")?.str()?, row.value().get("until")?.int()?);
            let is_one = until > now && (1..=DRAFT).contains(&text.len());
            is_one.then(|| Draft { id: id.into(), text: text.into(), until, n: row.n(), device: row.device().into_owned() })
        };
        let mut all: Vec<_> = self.rows.iter().filter_map(draft).collect();
        all.sort_by_key(|draft| std::cmp::Reverse(draft.until));
        all
    }
    /// Keeps what is being written in a chat, or that it was sent or emptied. `from`: the one that was loaded there, which is
    /// changed only where nobody changed it since; another device's is taken over under a `new` name. The name it has now,
    /// or none where there is nothing to keep. One that is too long is kept on this device alone, by the app.
    pub fn write(&mut self, place: (&str, &str), text: &str, from: Option<&Draft>, new: &str, device: &str, now: i64) -> Option<String> {
        drop_ended(&mut self.rows, now);
        let chat = of_chat(place.0, place.1);
        let is_same = |from: &&Draft| {
            let row = self.rows.get(&from.id);
            from.id.starts_with(&chat) && row.is_some_and(|row| row.n() == from.n && row.device() == from.device.as_str() && !row.value().is_null())
        };
        let from = from.filter(is_same);
        let id = from.filter(|from| from.device == device).map_or_else(|| format!("{chat}{new}"), |from| from.id.clone());
        let is_kept = (1..=DRAFT).contains(&text.len());
        if let Some(from) = from.filter(|from| from.id != id || !is_kept) {
            self.edit(&from.id, &Json::Null, device);
            // Its end stays with it, until when no device can bring it back.
            if let Some(mut row) = self.rows.get(&from.id).cloned() {
                row.set("expires", from.until);
                self.rows.put(&from.id, row);
            }
        }
        if !is_kept {
            return None;
        }
        self.edit(&id, &json!({ "text": text, "until": now + 7 * DAY }), device);
        Some(id)
    }
}

/// The record with those rows in it, and whatever else was in it.
fn whole(record: &Map, items: Json) -> Map {
    let mut next = record.clone();
    next.set("v", 1i64);
    next.set("items", items);
    next
}

/// Lets go of the unfinished messages whose time is over, and of what is left of those that were sent.
fn drop_ended(rows: &mut Rows, now: i64) {
    rows.retain(|name, row| {
        let ends = if row.value().map().is_some() { row.value().get("until").cloned() } else { row.get("expires").cloned() };
        !is_ours(name) || ends.as_ref().and_then(Json::int).is_none_or(|end| end > now)
    });
}

pub(super) fn of_chat(account: &str, chat: &str) -> String {
    format!("{}:", hidden_name(account, "draft", chat, None))
}

/// A name as a line has it.
fn label_of(name: &str) -> String {
    units::trim(name).chars().take(96).collect()
}

/// An account at another app, or a workspace of one, as a line: its hidden name and what is said of it. `kept` and `hidden`
/// where the person can choose which workspaces are kept.
pub fn connection(account: &str, network: &str, user: &str) -> (String, Json) {
    (hidden_name(account, network, user, None), json!({ "network": network }))
}
pub fn workspace(account: &str, network: &str, user: &str, of: (&str, &str), chosen: Option<(bool, bool)>) -> (String, Json) {
    let (id, name) = of;
    let parent = hidden_name(account, network, user, None);
    let mut it = json!({ "network": network, "parent": parent, "label": label_of(name) }).into_map();
    if let Some((is_kept, is_hidden)) = chosen {
        it.set("enabled", is_kept);
        it.set("hidden", is_hidden);
    }
    (hidden_name(account, network, user, Some(id)), it.into())
}

/// A setting of a pack that is the same on every device: its line's name, the choice it is kept under here, and what it may be.
#[derive(Clone, Debug, PartialEq)]
pub struct Setting {
    pub name: String,
    pub choice: String,
    pub values: Vec<String>,
}

/// The settings that are kept the same, of the reviewed packs that run: switches and choices, by the very copy they are of.
/// Never those of a pack that does something as texts come, which each device is asked for.
pub fn settings(account: &str, packs: &Installed) -> Vec<Setting> {
    let mut all = Vec::new();
    for one in packs.store.iter().filter(|one| one.is_running && !one.is_paused) {
        let Some(pack) = one.pack.as_ref().filter(|pack| pack.rules().is_none_or(|rules| rules.incoming.is_empty())) else { continue };
        for setting in &pack.settings {
            let values = match &setting.kind {
                Kind::Toggle(_) => vec!["on".into(), "off".into()],
                Kind::Choice(values, _) => values.clone(),
                _ => continue,
            };
            let Some(key) = &setting.key else { continue };
            let listed = super::names::listed(&one.id);
            all.push(Setting { name: hidden_name(account, &listed, &one.sha256, Some(key)), choice: format!("plugin_{listed}_{key}"), values });
        }
    }
    all
}
