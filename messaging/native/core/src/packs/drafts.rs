//! Packs that somebody is making: loaded as they are, never reviewed, and running only in developer mode. The person agrees
//! to what one can do before it is switched on, and again where a newer copy can do more.
use super::format::{Asked, Does, Issue, MOST, Pack, read};
use super::installed::{Do, Installed, PACKAGE, plain, switches};
use super::names::{is_apps_id, is_id, listed};
use super::reach::are_all_in;
use crate::json;
use crate::json::Json;

pub(super) fn developer_problem(allowed: bool, enabled: bool) -> Option<&'static str> {
    if !allowed {
        Some("not_here")
    } else if !enabled {
        Some("dev_mode_off")
    } else {
        None
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Draft {
    pub id: String,
    /// Where it came from, as the app says it.
    pub source: Json,
    pub since: i64,
    /// The newest copy; none where that is no pack. An older one runs on then.
    pub newest: Option<Pack>,
    pub sha256: Option<String>,
    pub issues: Vec<Issue>,
    /// The copy that runs, or would, and its hash.
    pub runs: Option<(Pack, String)>,
    /// What the person agreed to; none until they first did.
    pub agreed: Option<Vec<String>>,
    /// For devices that keep the sentences the person saw.
    shown: Option<Vec<String>>,
    pub is_running: bool,
    pub is_paused: bool,
    problem: Option<&'static str>,
    /// The switches that the newest copy names, where it is no pack.
    switches: Option<Vec<String>>,
}

/// One as its folder has it.
#[derive(Clone, Debug, Default)]
pub struct Source {
    pub id: String,
    pub package: Vec<u8>,
    pub source: Option<Json>,
    pub shown: Option<Vec<String>>,
    pub changed: i64,
}

fn folder(id: &str) -> String {
    format!("dev/{id}")
}

pub(super) fn has_effects(pack: &Pack) -> bool {
    matches!(pack.does, Does::Effects(_))
}

impl Installed {
    pub(super) fn draft_effects(&self, draft: &Draft) -> bool {
        draft.newest.as_ref().is_some_and(has_effects) && !self.is_unagreed(draft)
    }

    pub fn draft(&self, id: &str) -> Option<&Draft> {
        self.drafts.iter().find(|draft| draft.id == id)
    }
    fn shown(&self, draft: &Draft, pack: &Pack) -> Vec<String> {
        draft.shown.clone().unwrap_or_else(|| self.lines(pack))
    }
    /// Whether the newest copy can do something the person hasn't agreed to.
    pub fn is_unagreed(&self, draft: &Draft) -> bool {
        let agreed = |pack| draft.agreed.as_ref().is_some_and(|agreed| are_all_in(&self.shown(draft, pack), agreed));
        draft.newest.as_ref().is_some_and(|pack| !agreed(pack))
    }
    /// Why it isn't on, or may not be.
    pub fn draft_problem(&self, draft: &Draft) -> Option<&'static str> {
        let others =
            [(!self.is_developer, "dev_mode_off"), (draft.is_running && draft.is_paused, "paused"), (self.is_unagreed(draft), "needs_consent")];
        draft.problem.or_else(|| others.into_iter().find(|(is_so, _)| *is_so).map(|(_, code)| code))
    }

    pub(super) fn open_drafts(&mut self, all: Vec<Source>) {
        for it in all.into_iter().filter(|it| is_id(&it.id) && !is_apps_id(&it.id)) {
            let checked = read(&it.package, Asked { app: &self.here.app, to_send: false });
            let sha256 = checked.canonical.map(|(_, hash)| hash);
            let newest = checked.pack.filter(|pack| pack.id == it.id);
            let source = it.source.unwrap_or(Json::Null);
            let agreed = source.get("agreed").and_then(Json::list).map(|all| all.iter().filter_map(|line| line.str().map(Into::into)).collect());
            self.drafts.push(Draft {
                since: source.get("loadedAt").and_then(Json::int).unwrap_or(it.changed),
                is_paused: sha256.as_ref().is_some_and(|sha256| self.is_paused(&it.id, sha256)),
                runs: newest.clone().zip(sha256.clone()),
                problem: newest.is_none().then_some("invalid"),
                switches: switches(&it.package).filter(|_| newest.is_none()),
                issues: checked.issues,
                id: it.id,
                is_running: false,
                source,
                newest,
                sha256,
                agreed,
                shown: it.shown,
            });
        }
        self.drafts.sort_by_key(|draft| draft.since);
        if self.is_developer {
            self.start_drafts();
        }
    }

    /// Developer mode was switched.
    pub fn develop(&mut self, on: bool) {
        self.is_developer = on;
        if on && self.here.has_drafts {
            self.start_drafts();
        } else {
            self.drafts.iter_mut().for_each(|draft| draft.is_running = false);
        }
        self.index();
    }

    fn start_drafts(&mut self) {
        for at in 0..self.drafts.len() {
            let draft = &self.drafts[at];
            let Some((pack, _)) = draft.runs.as_ref().filter(|_| !draft.is_running) else { continue };
            let problem = match draft.problem {
                _ if self.stored(&draft.id).is_some() => Some("id_installed"),
                _ if self.room(pack, "").is_err() => Some("too_many_packs"),
                Some("id_installed" | "too_many_packs") => None,
                other => other,
            };
            let is_running = !matches!(problem, Some("id_installed" | "too_many_packs"));
            if is_running && self.is_unagreed(draft) {
                self.to_do.push(Do::Switch(listed(&draft.id), false));
            }
            let draft = &mut self.drafts[at];
            (draft.problem, draft.is_running) = (problem, is_running);
        }
    }

    /// Loads a pack, or a newer copy of one. What is wrong with a copy that is no pack is in its issues.
    pub fn load(&mut self, package: Vec<u8>, source: Json, on: bool, now: i64) -> Result<(), &'static str> {
        self.load_shown(package, source, on, now, None)
    }

    pub fn load_shown(&mut self, package: Vec<u8>, source: Json, on: bool, now: i64, shown: Option<Vec<String>>) -> Result<(), &'static str> {
        if let Some(problem) = developer_problem(self.here.has_drafts, self.is_developer) {
            return Err(problem);
        }
        if package.len() > MOST {
            return Err("too_large");
        }
        let checked = read(&package, Asked { app: &self.here.app, to_send: false });
        let is_new = |id: &String| is_id(id) && !is_apps_id(id);
        let id = checked.pack.as_ref().map(|pack| pack.id.clone()).or_else(|| plain(&package)?.get_text("id").filter(is_new));
        // One that can't be told from others is not kept.
        let Some(id) = id else { return Err("invalid") };
        if self.stored(&id).is_some() {
            return Err("id_installed");
        }
        if let Some(pack) = &checked.pack {
            self.room(pack, &id)?;
        }
        let at = self.drafts.iter().position(|draft| draft.id == id).unwrap_or_else(|| {
            self.drafts.push(Draft { id: id.clone(), ..Draft::default() });
            self.drafts.len() - 1
        });
        let sha256 = checked.canonical.map(|(_, hash)| hash);
        let mut draft = std::mem::take(&mut self.drafts[at]);
        let before = draft.runs.take();
        draft.source = source;
        draft.shown = shown;
        draft.since = now;
        draft.issues = checked.issues;
        draft.newest = checked.pack;
        draft.sha256.clone_from(&sha256);
        draft.switches = None;
        let is_pack = if let Some((pack, sha256)) = draft.newest.clone().zip(sha256) {
            self.switch_new_jobs_off(&pack, before.as_ref().map(|(pack, _)| pack));
            draft.is_paused = self.keep_pause(&id, &sha256);
            draft.runs = Some((pack, sha256));
            draft.is_running = true;
            draft.problem = None;
            true
        } else {
            draft.switches = switches(&package);
            draft.problem = Some(if before.is_some() { "new_copy_invalid" } else { "invalid" });
            draft.runs = before;
            false
        };
        let is_unagreed = self.is_unagreed(&draft);
        self.drafts[at] = draft;
        self.to_do.push(Do::Write(format!("{}/{PACKAGE}", folder(&id)), package));
        self.save(at);
        if is_pack && (is_unagreed || on) {
            self.to_do.push(Do::Switch(listed(&id), !is_unagreed));
        }
        if self.drafts[at].source.get_str("kind") == Some("api") {
            self.to_do.push(Do::Tell("loaded", id));
        }
        self.index();
        is_pack.then_some(()).ok_or("invalid")
    }

    /// Writes where one came from, when, and what was agreed to.
    fn save(&mut self, at: usize) {
        let draft = &self.drafts[at];
        let mut it = json!({ "v": 1 }).into_map();
        for (name, one) in draft.source.members() {
            it.set(name, one.clone());
        }
        it.set("loadedAt", draft.since);
        it.set("agreed", draft.agreed.clone());
        self.to_do.push(Do::Write(format!("{}/source.json", folder(&draft.id)), Json::Map(it).to_string().into_bytes()));
    }

    /// The person agreed to all that the copy with that hash can do, and it is switched on.
    pub fn agree(&mut self, id: &str, sha256: &str) -> Result<(), &'static str> {
        let at = self.drafts.iter().position(|draft| draft.id == id).ok_or("not_found")?;
        let draft = &self.drafts[at];
        let pack = draft.newest.as_ref().ok_or("invalid")?;
        if draft.sha256.as_deref() != Some(sha256) {
            return Err("changed");
        }
        self.drafts[at].agreed = Some(self.shown(draft, pack));
        self.save(at);
        self.to_do.push(Do::Switch(listed(id), true));
        Ok(())
    }

    /// Whether what a pack draws as one types may be drawn: its lines were agreed to.
    pub fn may_draw(&self, id: &str) -> bool {
        match (self.stored(id), self.draft(id)) {
            (Some(one), _) => one.is_running && one.pack.as_ref().is_some_and(has_effects),
            (None, Some(draft)) => draft.is_running && self.draft_effects(draft),
            _ => false,
        }
    }

    pub fn drop_draft(&mut self, id: &str) -> bool {
        let Some(at) = self.drafts.iter().position(|draft| draft.id == id) else { return false };
        let draft = self.drafts.remove(at);
        let pack = draft.newest.as_ref().or(draft.runs.as_ref().map(|(pack, _)| pack));
        // Those of the copy that ran, and of the newest where that is no pack.
        let of_pack = pack.map(|pack| pack.rules().into_iter().flat_map(|rules| &rules.incoming).map(|one| one.setting.clone()).collect::<Vec<_>>());
        let switches = match (of_pack, draft.switches) {
            (Some(all), more) => Some(all.into_iter().chain(more.into_iter().flatten()).collect()),
            (None, more) => more,
        };
        self.forget(id, switches, false);
        self.to_do.push(Do::Delete(folder(id)));
        self.pause(id, None);
        self.index();
        true
    }
}
