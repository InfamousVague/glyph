//! The packs on this device. A reviewed copy becomes visible only once all of its files are in place.
use super::drafts::Source;
use super::installed::{Copy, Do, Here, Installed, Kept, Ready, Wanted};
use super::review::{self, Trusted};
use crate::json::Json;
use crate::running::{self, Core, Engine};
use crate::{calls, wire};

#[derive(Default)]
pub struct Packs {
    pub installed: Installed,
    pub(super) market: super::market::Market,
    // A catalogue refresh or registry recheck must not reset backoff for an
    // unchanged artifact. New package bytes have a different key.
    pub(super) retries: std::collections::HashMap<String, super::sync::PluginRetry>,
    pub(super) store: super::market_device::Store,
    ready: Option<Ready>,
    started: bool,
    pub(super) changed: bool,
    withdrawn: usize,
    reset: bool,
}

impl Engine for Packs {
    fn settle(&mut self) {
        self.changed = false;
        self.reset = false;
        self.withdrawn = self.installed.revocations.len();
    }
}

wire! {
    pub struct PackCopy {
        pub id: String,
        pub version: String,
        pub package: Option<Vec<u8>>,
        pub approval: String,
        pub listing: String,
        pub changed: i64,
    }
    pub struct PackSource {
        pub id: String,
        pub package: Vec<u8>,
        pub source: String,
        pub changed: i64,
        pub shown: Option<Vec<String>>,
    }
    pub struct PackStart {
        pub app: String,
        pub phone: bool,
        pub store: bool,
        pub drafts: bool,
        pub services: bool,
        pub developer: bool,
        pub keys: Vec<String>,
        pub team: Option<Vec<String>>,
        pub revoked: String,
        pub unverified: String,
        pub floor: String,
        pub paused: String,
        pub copies: Vec<PackCopy>,
        pub sources: Vec<PackSource>,
    }
    pub struct PackStored {
        pub id: String,
        pub version: String,
        pub sha256: String,
        pub since: i64,
        pub approval: Option<String>,
        pub listing: String,
        pub developer: Option<String>,
        pub readable: bool,
        pub effects: bool,
        pub running: bool,
        pub paused: bool,
        pub problem: Option<String>,
    }
    pub struct PackDraft {
        pub id: String,
        pub source: String,
        pub since: i64,
        pub sha256: Option<String>,
        pub runs: Option<String>,
        pub agreed: Option<Vec<String>>,
        pub consent: bool,
        pub effects: bool,
        pub running: bool,
        pub paused: bool,
        pub problem: Option<String>,
    }
    pub struct PacksShown {
        pub reset: bool,
        pub store: Vec<PackStored>,
        pub drafts: Vec<PackDraft>,
        pub revoked: Vec<String>,
        pub retired: Vec<String>,
        pub signatures: u32,
        pub updates: Vec<String>,
        pub changed: Vec<String>,
    }
    pub struct PackFile {
        pub path: String,
        pub bytes: Vec<u8>,
    }
    pub struct PackWanted {
        pub package: Vec<u8>,
        pub approval: String,
        pub listed_at: Option<i64>,
        pub on: bool,
        pub agreed: Option<String>,
        pub replaces: Option<String>,
        pub floor: String,
    }
    pub struct PackWrite {
        pub problem: Option<String>,
        pub files: Vec<PackFile>,
        pub undo: Option<String>,
    }
}

const PAUSED: &str = "plugins_paused";

fn restore_pauses(core: &mut Core) {
    let paused = Json::read(core.kept(PAUSED)).map(Json::into_map).unwrap_or_default();
    core.packs.installed.paused = paused;
}

pub(super) fn reviewers(core: &mut Core, team: Option<Vec<String>>, list: Option<&Json>) -> u32 {
    let all = &mut core.packs.installed;
    if list.is_none() && all.trusted.team == team {
        return 0;
    }
    all.trusted.team = team;
    let reset = all.update_history(list, core.now);
    if !reset && list.is_none() {
        return 0;
    }
    let stopped = all.to_do.iter().filter(|one| matches!(one, Do::Tell("withdrawn", _))).count();
    core.packs.reset |= reset;
    finish(core);
    stopped as u32
}

fn finish(core: &mut Core) {
    core.packs.changed = true;
    for one in std::mem::take(&mut core.packs.installed.to_do) {
        match one {
            Do::Write(path, bytes) => running::pack_write(core, &path, &bytes),
            Do::Delete(path) => running::pack_delete(core, &path),
            Do::Keep(name, value) if name == PAUSED => core.keep(PAUSED, value),
            Do::Keep(name, value) => running::pack_keep(core, &name, &value),
            Do::Clear(prefix, on) => running::pack_clear(core, &prefix, on),
            Do::Switch(id, on) => running::pack_switch(core, &id, on),
            Do::Tell(code, id) => running::pack_tell(core, code, &id),
            Do::Sort => running::pack_sort(core),
        }
    }
}

calls! {
    now {
        /// Whether the wallet signed the words put to it.
        pub fn pack_signed(key: &str, words: &str, signature: &str) -> bool {
            review::is_wallets(key, words, signature)
        }
        /// A package and its approval outside the registry.
        pub fn pack_approved(
            approval: &str,
            id: &str,
            version: &str,
            sha256: &str,
            keys: Vec<String>,
            retired: Vec<String>,
        ) -> bool {
            let trust = Trusted { team: Some(keys.clone()), keys, retired: retired.into_iter().collect() };
            Json::read(approval)
                .as_ref()
                .and_then(review::Approval::read)
                .is_some_and(|a| a.is_for(id, version, sha256) && a.is_by(&trust) && a.is_signed())
        }
        /// Who may review packages, as the contract answered.
        pub fn pack_team(answer: &str) -> Option<Vec<String>> {
            review::team(answer)
        }
        /// What a reviewer signs for one visit to the queue.
        pub fn pack_visit(key: &str, at: i64) -> String {
            review::visit_words(key, at)
        }
        /// What a reviewer signs to approve one package.
        pub fn pack_approve(id: &str, version: &str, sha256: &str) -> String {
            review::Approval::team_words(id, version, sha256)
        }
        /// What a reviewer signs to withdraw one package.
        pub fn pack_revoke(id: &str, sha256: &str, at: i64, why: &str) -> String {
            review::Revocation::team_words(id, sha256, at, why)
        }
        /// A development copy's id, even where its rules have errors.
        pub fn pack_id(bytes: &[u8]) -> Option<String> {
            super::installed::plain(bytes)?.get_text("id").filter(|id| super::names::is_id(id) && !super::names::is_apps_id(id))
        }
    }
    turn {
        /// Begins from the folders of this device and the choices it kept.
        pub fn packs_begin(core: &mut Core, start: PackStart) {
            let here = Here {
                app: start.app,
                on_phone: start.phone,
                has_store: start.store,
                has_drafts: start.drafts,
                has_services: start.services,
            };
            let trusted = Trusted { keys: start.keys, team: start.team, ..Trusted::default() };
            let copies = start
                .copies
                .into_iter()
                .map(|it| Copy {
                    id: it.id,
                    version: it.version,
                    package: it.package,
                    approval: Json::read(&it.approval),
                    listing: Json::read(&it.listing),
                    changed: it.changed,
                })
                .collect();
            let drafts = start
                .sources
                .into_iter()
                .map(|it| Source {
                    id: it.id,
                    package: it.package,
                    source: Json::read(&it.source),
                    changed: it.changed,
                    shown: it.shown,
                })
                .collect();
            let kept = Kept {
                revoked: Json::read(&start.revoked),
                unverified: Json::read(&start.unverified),
                floor: Json::read(&start.floor),
                paused: Json::read(&start.paused),
                copies,
                drafts,
                is_developer: start.developer,
            };
            core.keep(PAUSED, start.paused);
            let retries = std::mem::take(&mut core.packs.retries);
            *core.packs =
                Packs { installed: Installed::open(here, trusted, kept), retries, started: true, reset: true, ..Packs::default() };
            finish(core);
        }
        /// Checks a reviewed copy and returns the files to put in place, or the first reason to refuse.
        pub fn pack_want(core: &mut Core, wanted: PackWanted, team: Option<Vec<String>>) -> PackWrite {
            restore_pauses(core);
            reviewers(core, team, None);
            let all = &mut *core.packs;
            let PackWanted { package, approval, listed_at, on, agreed, replaces, floor } = wanted;
            // App choices may have been restored since this registry was opened.
            all.installed.floor = Json::read(&floor).map(Json::into_map).unwrap_or_default();
            let wanted =
                Wanted { package, approval: Json::read(&approval).unwrap_or_default(), listed_at, is_on: on, agreed, replaces };
            let offer = if all.ready.is_some() { Err("busy") } else { all.installed.check_wanted(wanted, core.now) };
            match offer {
                Ok(mut ready) => {
                    let files =
                        std::mem::take(&mut ready.files).into_iter().map(|(path, bytes)| PackFile { path, bytes }).collect();
                    let undo = ready.undo.clone();
                    all.ready = Some(ready);
                    PackWrite { problem: None, files, undo }
                }
                Err(code) => PackWrite { problem: Some(code.into()), files: vec![], undo: None },
            }
        }
        /// Whether every file was written. None when the pack is running.
        pub fn pack_written(core: &mut Core, written: bool) -> Option<String> {
            let Some(ready) = core.packs.ready.take() else { return Some("changed".into()) };
            let code = if written { core.packs.installed.install(ready).err() } else { Some("io") };
            if code.is_none() {
                finish(core);
            }
            code.map(Into::into)
        }
        /// Removes one installed copy and clears its switches.
        pub fn pack_remove(core: &mut Core, id: &str, forget: bool) -> bool {
            let done = core.packs.installed.remove(id, forget);
            if done {
                finish(core);
            }
            done
        }
        /// Developer mode was switched on or off.
        pub fn pack_develop(core: &mut Core, on: bool) {
            core.packs.installed.develop(on);
            finish(core);
        }
        /// A new development copy and the permission lines shown here.
        pub fn pack_load(
            core: &mut Core,
            package: Vec<u8>,
            source: &str,
            on: bool,
            shown: Option<Vec<String>>,
        ) -> Option<String> {
            restore_pauses(core);
            let code =
                core.packs.installed.load_shown(package, Json::read(source).unwrap_or_default(), on, core.now, shown).err();
            if !core.packs.installed.to_do.is_empty() {
                finish(core);
            }
            code.map(Into::into)
        }
        /// The person has agreed to this exact copy.
        pub fn pack_agree(core: &mut Core, id: &str, sha256: &str) -> Option<String> {
            let code = core.packs.installed.agree(id, sha256).err();
            if code.is_none() {
                finish(core);
            }
            code.map(Into::into)
        }
        /// Removes a development copy, including its old switches.
        pub fn pack_drop(core: &mut Core, id: &str) -> bool {
            let done = core.packs.installed.drop_draft(id);
            if done {
                finish(core);
            }
            done
        }
        /// Pauses a slow pack, or lets it run again.
        pub fn pack_pause(core: &mut Core, id: &str, paused: bool) {
            if paused {
                core.packs.installed.slowed(id);
            } else {
                core.packs.installed.go_on(id);
            }
            finish(core);
        }
        /// Takes the signed withdrawals and retirements. How many packs stopped running.
        pub fn packs_withdraw(core: &mut Core, list: Option<&str>, team: Option<Vec<String>>) -> u32 {
            reviewers(core, team, list.and_then(Json::read).as_ref())
        }
    }
    feed {
        /// The plugin registry, with only new withdrawals after the first view.
        pub fn packs_shown(core: &Core, first: bool) -> Option<PacksShown> {
            let packs = &core.packs;
            if !packs.started || (!first && !packs.changed) {
                return None;
            }
            let all = &packs.installed;
            let store = all
                .store
                .iter()
                .map(|it| PackStored {
                    id: it.id.clone(),
                    version: it.version.clone(),
                    sha256: it.sha256.clone(),
                    since: it.since,
                    approval: it.approval.as_ref().map(|a| a.json().to_string()),
                    listing: Json::Map(it.listing.clone()).to_string(),
                    developer: it.developer.clone(),
                    readable: it.pack.is_some(),
                    effects: it.pack.as_ref().is_some_and(super::drafts::has_effects),
                    running: it.is_running,
                    paused: it.is_paused,
                    problem: match it.problem {
                        Some("revoked") => all.review_problem(&it.id, &it.sha256),
                        problem => problem.or((it.is_running && it.is_paused).then_some("paused")),
                    }.map(Into::into),
                })
                .collect();
            let drafts = all
                .drafts
                .iter()
                .map(|it| PackDraft {
                    id: it.id.clone(),
                    source: it.source.to_string(),
                    since: it.since,
                    sha256: it.sha256.clone().filter(|_| it.newest.is_some()),
                    runs: it.runs.as_ref().map(|(_, sha)| sha.clone()),
                    agreed: it.agreed.clone(),
                    consent: all.is_unagreed(it),
                    effects: all.draft_effects(it),
                    running: it.is_running,
                    paused: it.is_paused,
                    problem: all.draft_problem(it).map(Into::into),
                })
                .collect();
            let reset = first || packs.reset;
            let revoked =
                all.revocations.iter().skip(if reset { 0 } else { packs.withdrawn }).map(|it| it.json().to_string()).collect();
            let mut retired: Vec<_> = all.trusted.retired.iter().cloned().collect();
            retired.sort();
            let updates = packs.market.updates(all).iter().map(|(one, _)| one.id.clone()).collect();
            let changed =
                all.store.iter().filter(|one| packs.market.is_anothers(&one.id, all)).map(|one| one.id.clone()).collect();
            Some(PacksShown { reset, store, drafts, revoked, retired, signatures: all.signatures, updates, changed })
        }
    }
}
