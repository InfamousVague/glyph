//! What a workspace screen or a plugin can address. A grant applies to a single stable tuple and
//! operation. The host supplies fresh account and channel facts at the time of the last tap.
use crate::crypto::sha256;
use crate::files::hex;
use crate::json::Json;
use crate::running::Core;
use crate::text::units;
use crate::time::{DAY, MINUTE};
use crate::{calls, json, names, wire};
use std::collections::HashMap;

pub(crate) mod collections;
pub(crate) mod page;
#[cfg(test)]
mod tests;

const LIMIT: usize = 50;
const GRANT_MS: i64 = 15 * MINUTE;
const LATER: &str = "workspace_expire";

names! {
    pub enum WorkspaceEffect { OpenSource, Save, Follow, Draft }
    pub enum WorkspaceOutcome { Completed, Denied, Stale, Unavailable, Full, Cancelled }
    pub enum WorkspaceUpdate { Restore, List, Save, Purge, Observe, Gap }
    pub enum WorkspaceChange { Saved, Following, Edited, Reaction, Reply, Deleted, Gap }
}
use WorkspaceOutcome::*;

wire! {
    /// A single observation may only update the corresponding provider row.
    pub struct WorkspaceObservation<'a> {
        pub account:&'a str,pub team:&'a str,pub chat:&'a str,pub message:&'a str,
        pub allowed:bool,pub change:WorkspaceChange,pub revision:Option<&'a str>,
    }
    pub struct WorkspaceInvocation<'a> {
        pub caller:&'a str,pub operation:WorkspaceEffect,pub destination:WorkspaceAddress,pub active:bool,
    }
    pub struct WorkspacePermitCheck<'a> {
        pub plugin:&'a str,pub address:WorkspaceAddress,pub effect:WorkspaceEffect,pub issued:i64,
        pub caller:&'a str,pub destination:WorkspaceAddress,pub operation:WorkspaceEffect,pub now:i64,pub active:bool,
    }
    pub struct WorkspaceProjectionInput<'a> {
        pub provider:&'a str,pub saved:&'a str,pub now:i64,pub update:WorkspaceUpdate,
        pub plugin:Option<&'a str>,pub account:Option<&'a str>,pub team:Option<&'a str>,pub chat:Option<&'a str>,
        pub message:Option<&'a str>,pub handle:Option<&'a str>,pub address:Option<WorkspaceAddress>,pub label:Option<&'a str>,
        pub follow:bool,pub allowed:bool,pub change:Option<WorkspaceChange>,pub revision:Option<&'a str>,
    }
    pub struct PluginWorkspaceEffect {
        pub replace: bool,
        pub notify: bool,
    }
    pub struct WorkspaceProjection {
        pub effect:PluginWorkspaceEffect,
        pub empty:bool,
        pub kept:String,
        pub items:Vec<WorkspaceSource>,
        pub result:WorkspaceOutcome,
    }
    /// The seven strings kept in the provider's cache, in order.
    pub struct WorkspaceAddress {
        pub provider:String,
        pub account:String,
        pub team:String,
        pub chat:String,
        pub parent:String,
        pub root:String,
        pub message:String,
    }
    /// Membership and availability are checked again whenever a reference is used.
    pub struct WorkspaceAccess {
        pub provider:String,
        pub account:String,
        pub team:String,
        pub chat:String,
        pub parent:String,
        pub synced:bool,
        pub hidden:bool,
        pub ready:bool,
        pub connected:bool,
        pub member:bool,
        pub thread:bool,
        pub threads:bool,
        pub muted:bool,
        pub channel_muted:bool,
        pub archived:bool,
        pub can_send:bool,
        pub slowmode:u32,
    }
    /// Facts about the requested ids. No message text crosses for these checks.
    pub struct WorkspaceMessageState {
        pub root_present:bool,
        pub message_root:Option<String>,
        pub sending:bool,
        pub latest_mine:Option<i64>,
    }
    pub struct WorkspaceSource {
        pub plugin:String,
        pub address:WorkspaceAddress,
        pub handle:String,
        pub label:String,
        pub expires:i64,
        pub change:WorkspaceChange,
    }
}

impl WorkspaceAddress {
    fn parts(&self) -> Json {
        Json::from(vec![self.provider.as_str(), &self.account, &self.team, &self.chat, &self.parent, &self.root, &self.message])
    }
    fn read(it: &Json) -> Option<Self> {
        let [provider, account, team, chat, parent, root, message] = it.list()? else { return None };
        Some(Self {
            provider: provider.text()?.into(),
            account: account.text()?.into(),
            team: team.text()?.into(),
            chat: chat.text()?.into(),
            parent: parent.text()?.into(),
            root: root.text()?.into(),
            message: message.text()?.into(),
        })
    }
    fn handle(&self) -> String {
        hex(&sha256(self.parts().to_string().as_bytes()))
    }
    fn check(&self, effect: WorkspaceEffect, state: &WorkspaceAccess, found: &WorkspaceMessageState, now: i64) -> WorkspaceOutcome {
        if state.provider != self.provider
            || self.account.is_empty()
            || state.account != self.account
            || state.team != self.team
            || !state.synced
            || state.hidden
        {
            return Denied;
        }
        if !state.ready || !state.connected {
            return Unavailable;
        }
        if state.chat != self.chat || !state.member || state.parent != self.parent || state.thread && self.parent.is_empty() {
            return Denied;
        }
        if effect == WorkspaceEffect::Follow && (state.muted || state.channel_muted) {
            return Denied;
        }
        if effect == WorkspaceEffect::Draft && (!state.can_send || state.archived) {
            return Denied;
        }
        if !self.root.is_empty() && (!state.threads || !found.root_present) {
            return Stale;
        }
        if !self.message.is_empty() && (found.sending || found.message_root.as_deref() != Some(self.root.as_str())) {
            return Stale;
        }
        if effect == WorkspaceEffect::Draft
            && state.slowmode > 0
            && found.latest_mine.is_some_and(|at| at > now.saturating_sub(i64::from(state.slowmode) * 1000))
        {
            return Unavailable;
        }
        Completed
    }
}

struct Grant {
    plugin: String,
    address: WorkspaceAddress,
    effect: WorkspaceEffect,
    expires: i64,
}

struct Source {
    item: WorkspaceSource,
    seen: Vec<String>,
}

impl Source {
    fn watching(&self) -> bool {
        workspace_watching(self.item.change)
    }
    fn encode(&self) -> Json {
        let it = &self.item;
        json!({"plugin":it.plugin.as_str(),"ref":it.address.parts(),"label":it.label.as_str(),"expires":it.expires,
            "change":format!("{:?}",it.change).to_ascii_lowercase(),"seen":self.seen.clone()})
    }
    fn read(data: &Json, provider: &str, now: i64, restoring: bool) -> Option<Self> {
        let address = WorkspaceAddress::read(data.get("ref")?)?;
        if address.provider != provider || address.account.is_empty() || address.message.is_empty() {
            return None;
        }
        let label = data.get_text("label")?;
        let expires = data.get("expires")?.int()?;
        let seen = data.get("seen")?.list()?;
        if units::length(&label) > 80 || expires <= now || expires > 8_640_000_000_000_000 || seen.len() > 8 {
            return None;
        }
        let seen = seen.iter().map(|v| v.text().map(String::from)).collect::<Option<_>>()?;
        let change = WorkspaceChange::named(data.get_str("change")?)?;
        if format!("{change:?}").to_ascii_lowercase() != data.get_str("change")? {
            return None;
        }
        let item = WorkspaceSource { plugin: data.get_text("plugin")?, handle: address.handle(), address, label, expires, change };
        let mut source = Self { item, seen };
        if restoring && source.watching() {
            source.item.change = WorkspaceChange::Gap
        }
        Some(source)
    }
}

#[derive(Default)]
pub struct Workspaces {
    sources: HashMap<String, Vec<Source>>,
    grants: HashMap<u32, Grant>,
    next: u32,
}

impl crate::running::Engine for Workspaces {}

impl Workspaces {
    fn save(&mut self, now: i64, plugin: &str, address: WorkspaceAddress, label: &str, follow: bool) -> WorkspaceOutcome {
        if units::trim(label).is_empty() || units::length(label) > 80 || address.message.is_empty() || address.account.is_empty() {
            return Denied;
        }
        let Some(items) = self.sources.get_mut(&address.provider) else { return Denied };
        items.retain(|s| s.item.expires > now);
        let handle = address.handle();
        if let Some(i) = items.iter().position(|s| s.item.plugin == plugin && s.item.handle == handle) {
            if items[i].item.change == WorkspaceChange::Deleted {
                return Stale;
            }
            items.remove(i);
        } else if items.iter().filter(|s| s.item.plugin == plugin && s.item.address.account == address.account).count() >= LIMIT {
            return Full;
        }
        let item = WorkspaceSource {
            plugin: plugin.into(),
            address,
            handle,
            label: units::trim(label).into(),
            expires: now.saturating_add(90 * DAY),
            change: if follow { WorkspaceChange::Following } else { WorkspaceChange::Saved },
        };
        items.insert(0, Source { item, seen: vec![] });
        Completed
    }
}

fn read_sources(text: &str, provider: &str, now: i64, restoring: bool) -> Vec<Source> {
    let mut entries = vec![];
    let mut counts = HashMap::new();
    if let Some(Json::List(all)) = Json::read(text) {
        for source in all.iter().filter_map(|v| Source::read(v, provider, now, restoring)) {
            let it = &source.item;
            let count = counts.entry((it.plugin.clone(), it.address.account.clone())).or_insert(0);
            if *count < LIMIT {
                entries.push(source);
                *count += 1
            }
        }
    }
    entries
}

fn observed(entries: &mut [Source], input: WorkspaceObservation<'_>) {
    let WorkspaceObservation { account, team, chat, message, allowed, change, revision } = input;
    let sig = revision.filter(|_| allowed).map(|text| hex(&sha256(text.as_bytes())));
    for source in entries {
        let r = &source.item.address;
        if r.team != team || r.account != account || r.chat != chat || r.message != message || source.item.change == WorkspaceChange::Deleted {
            continue;
        }
        if change == WorkspaceChange::Deleted {
            source.item.change = WorkspaceChange::Deleted;
            source.seen.clear();
        } else if source.watching() {
            if let Some(hash) = &sig {
                if source.seen.contains(hash) {
                    continue;
                }
                source.seen.push(hash.clone());
                if source.seen.len() > 8 {
                    source.seen.remove(0);
                }
                source.item.change = change;
            } else {
                source.item.change = WorkspaceChange::Gap
            }
        }
    }
}

fn expire(core: &mut Core) {
    let now = core.now;
    let vault = &mut core.workspace;
    vault.grants.retain(|_, g| g.expires > now);
    for items in vault.sources.values_mut() {
        items.retain(|s| s.item.expires > now)
    }
    let grants = vault.grants.values().map(|g| g.expires);
    let sources = vault.sources.values().flatten().map(|s| s.item.expires);
    match grants.chain(sources).min() {
        Some(at) => core.later(LATER, at.saturating_sub(now).min(DAY), expire),
        None => core.not_later(LATER),
    }
}

fn plugin_workspace_effect(update: WorkspaceUpdate, dirty: bool) -> PluginWorkspaceEffect {
    use WorkspaceUpdate::*;
    PluginWorkspaceEffect { replace: update != List, notify: dirty && !matches!(update, List | Restore | Gap) }
}

calls! {
    now {
        pub fn workspace_grant_ms() -> i64 { GRANT_MS }
        pub fn workspace_watching(change: WorkspaceChange) -> bool {
            !matches!(change, WorkspaceChange::Saved | WorkspaceChange::Deleted)
        }
        /// A local capability is spent synchronously with the final composer or plugin callback.
        pub fn workspace_permit(input:WorkspacePermitCheck<'_>)->bool {
            let WorkspacePermitCheck { plugin, address, effect, issued, caller, destination, operation, now, active } = input;
            active && plugin == caller && address == destination && effect == operation && now < issued.saturating_add(GRANT_MS)
        }
        /// A helper's local cache is updated in the same call as the message that changed it.
        /// The cache is already open. Only a restore marks existing subscriptions as interrupted.
        pub fn workspace_projection(input:WorkspaceProjectionInput<'_>)->WorkspaceProjection {
            let WorkspaceProjectionInput { provider, saved, now, update, plugin, account, team, chat, message, handle,
                address, label, follow, allowed, change, revision } = input;
            let mut entries = read_sources(saved, provider, now, update == WorkspaceUpdate::Restore);
            let mut result = Completed;
            let matches = |it: &WorkspaceSource| {
                plugin.is_none_or(|v| v == it.plugin)
                    && account.is_none_or(|v| v == it.address.account)
                    && team.is_none_or(|v| v == it.address.team)
                    && chat.is_none_or(|v| v == it.address.chat)
                    && handle.is_none_or(|v| v == it.handle)
            };
            match update {
                WorkspaceUpdate::Restore | WorkspaceUpdate::List => (),
                WorkspaceUpdate::Save => {
                    let mut local = Workspaces::default();
                    local.sources.insert(provider.into(), entries);
                    result = match (plugin, address, label) {
                        (Some(id), Some(at), Some(words)) if at.provider == provider => local.save(now, id, at, words, follow),
                        _ => Denied,
                    };
                    entries = local.sources.remove(provider).unwrap_or_default();
                }
                WorkspaceUpdate::Purge => entries.retain(|s| !matches(&s.item)),
                WorkspaceUpdate::Observe => {
                    if let (Some(account), Some(team), Some(chat), Some(message), Some(change)) = (account, team, chat, message, change) {
                        observed(&mut entries, WorkspaceObservation {account,team,chat,message,allowed,change,revision})
                    }
                }
                WorkspaceUpdate::Gap => {
                    for source in &mut entries {
                        if source.watching() && matches(&source.item) {
                            source.item.change = WorkspaceChange::Gap
                        }
                    }
                }
            }
            let kept = Json::List(entries.iter().map(Source::encode).collect()).to_string();
            // A filtered view can be empty while another tool still owns entries.
            let empty = entries.is_empty();
            let effect = plugin_workspace_effect(update, saved != kept);
            let items = entries.into_iter().map(|s| s.item).filter(|it| update != WorkspaceUpdate::List || matches(it)).collect();
            WorkspaceProjection { kept, items, result, effect, empty }
        }
        /// Capture only a current channel, with the same network as its workspace.
        pub fn workspace_capture(state: WorkspaceAccess, network: &str, chat: &str, root: &str, message: &str, sending: bool) -> Option<WorkspaceAddress> {
            if state.provider != network
                || state.account.is_empty()
                || state.chat != chat
                || !state.member
                || !state.synced
                || state.hidden
                || state.thread && state.parent.is_empty()
                || sending
                || !root.is_empty() && !state.threads
            {
                return None;
            }
            Some(WorkspaceAddress {
                provider: state.provider,
                account: state.account,
                team: state.team,
                chat: state.chat,
                parent: state.parent,
                root: root.into(),
                message: message.into(),
            })
        }
        /// Only this opaque handle goes to the tool.
        pub fn workspace_handle(address: WorkspaceAddress) -> String {
            address.handle()
        }
        pub fn workspace_check(
            address: WorkspaceAddress,
            effect: WorkspaceEffect,
            state: WorkspaceAccess,
            found: WorkspaceMessageState,
            now: i64,
        ) -> WorkspaceOutcome {
            address.check(effect, &state, &found, now)
        }
        pub fn workspace_draft(text: &str, composer: bool) -> bool {
            composer && !units::trim(text).is_empty() && units::length(text) <= 1800
        }
    }
    turn {
        /// A session replaced or closed. None closes it, and every previous grant goes with it.
        pub fn workspace_session(core: &mut Core, provider: &str, saved: Option<&str>) {
            core.workspace.grants.retain(|_, g| g.address.provider != provider);
            core.workspace.sources.remove(provider);
            if let Some(text) = saved {
                let entries = read_sources(text, provider, core.now, true);
                core.workspace.sources.insert(provider.into(), entries);
            }
            expire(core)
        }
        /// A plugin's one opportunity, kept in memory until it is spent or revoked.
        pub fn workspace_grant(core: &mut Core, plugin: String, address: WorkspaceAddress, effect: WorkspaceEffect) -> Option<u32> {
            let now = core.now;
            let vault = &mut core.workspace;
            if !vault.sources.contains_key(&address.provider) {
                return None;
            }
            vault.next = vault.next.checked_add(1)?;
            let id = vault.next;
            vault.grants.insert(id, Grant { plugin, address, effect, expires: now.saturating_add(GRANT_MS) });
            expire(core);
            Some(id)
        }
        pub fn workspace_revoke(core: &mut Core, id: u32) {
            core.workspace.grants.remove(&id);
        }
        /// Caller, operation and address are bound together. The last tap spends the grant even if the host cancels.
        pub fn workspace_use(core:&mut Core,id:u32,invocation:WorkspaceInvocation<'_>,state:WorkspaceAccess,found:WorkspaceMessageState)->WorkspaceOutcome {
            let WorkspaceInvocation { caller, operation, destination, active } = invocation;
            let Some(grant) = core.workspace.grants.get(&id) else { return Denied };
            if !active || grant.expires <= core.now || grant.plugin != caller || grant.effect != operation || grant.address != destination {
                return Denied;
            }
            let outcome = destination.check(operation, &state, &found, core.now);
            if outcome == Completed {
                core.workspace.grants.remove(&id);
            }
            outcome
        }
        /// Only a label and stable reference are kept, in the helper's private cache.
        pub fn workspace_save(core: &mut Core, plugin: &str, address: WorkspaceAddress, label: &str, follow: bool) -> WorkspaceOutcome {
            let now = core.now;
            let outcome = core.workspace.save(now, plugin, address, label, follow);
            expire(core);
            outcome
        }
        /// Remove one item, or purge the matching tool, chat or workspace at sign-out.
        pub fn workspace_purge(core: &mut Core, provider: &str, plugin: Option<&str>, team: Option<&str>, chat: Option<&str>, handle: Option<&str>) -> bool {
            let Some(entries) = core.workspace.sources.get_mut(provider) else { return false };
            let size = entries.len();
            entries.retain(|s| {
                let it = &s.item;
                plugin.is_some_and(|v| v != it.plugin)
                    || team.is_some_and(|v| v != it.address.team)
                    || chat.is_some_and(|v| v != it.address.chat)
                    || handle.is_some_and(|v| v != it.handle)
            });
            let changed = entries.len() != size;
            core.workspace.grants.retain(|_, g| {
                g.address.provider != provider
                    || plugin.is_some_and(|v| v != g.plugin)
                    || team.is_some_and(|v| v != g.address.team)
                    || chat.is_some_and(|v| v != g.address.chat)
                    || handle.is_some_and(|v| v != g.address.handle())
            });
            changed
        }
        /// An event on the helper's existing stream. A deletion is terminal. Remember only the last eight signatures.
        pub fn workspace_observe(core:&mut Core,provider:&str,input:WorkspaceObservation<'_>) {
            let Some(entries) = core.workspace.sources.get_mut(provider) else { return };
            observed(entries, input);
        }
        /// A lost connection leaves a gap in what is known of a watched source.
        pub fn workspace_gap(core: &mut Core, provider: &str, team: Option<&str>) {
            if let Some(entries) = core.workspace.sources.get_mut(provider) {
                for source in entries {
                    if source.watching() && team.is_none_or(|t| t == source.item.address.team) {
                        source.item.change = WorkspaceChange::Gap
                    }
                }
            }
        }
    }
    watch {
        /// The authenticated tool's own list, or the person's management page across tools.
        pub fn workspace_saved(core: &Core, provider: &str, account: &str, team: &str, plugin: Option<&str>) -> Vec<WorkspaceSource> {
            core.workspace
                .sources
                .get(provider)
                .into_iter()
                .flatten()
                .filter(|s| {
                    let it = &s.item;
                    it.expires > core.now && it.address.account == account && it.address.team == team && plugin.is_none_or(|p| p == it.plugin)
                })
                .map(|s| s.item.clone())
                .collect()
        }
        /// The part of the account cache to keep. Access grants never go to disk.
        pub fn workspace_kept(core: &Core, provider: &str) -> Option<String> {
            let all = core.workspace.sources.get(provider)?;
            Some(Json::List(all.iter().filter(|s| s.item.expires > core.now).map(Source::encode).collect()).to_string())
        }
    }
}
