//! Marketplace decisions shared by the installed registry, submission form and catalog.
use super::shop::MarketListing;
use super::{asks, format, installed::hash, market::Market, names::is_id, png};
use crate::json::{Json, Map};
use crate::running::Core;
use crate::text::{base64, units};
use crate::{calls, json, names, wire};
use std::collections::{HashMap, HashSet, VecDeque};

const MEMORY: usize = 64 << 20;
const SHOTS: usize = 24;
const WORKERS: u32 = 4;

#[derive(Default)]
pub struct Store {
    files: VecDeque<(String, Vec<u8>)>,
    shots: VecDeque<(String, Vec<u8>)>,
    bytes: usize,
    pub(super) fetching: VecDeque<String>,
    pub(super) pending: u32,
}
impl Store {
    fn get(&mut self, key: &str, shot: bool) -> Option<Vec<u8>> {
        let queue = if shot { &mut self.shots } else { &mut self.files };
        let i = queue.iter().position(|it| it.0 == key)?;
        let pair = queue.remove(i)?;
        let bytes = pair.1.clone();
        queue.push_back(pair);
        Some(bytes)
    }
    fn put(&mut self, key: &str, shot: bool, value: &[u8]) -> bool {
        if value.len() > if shot { 1 << 20 } else { format::MOST } || hash(value) != key {
            return false;
        }
        if self.get(key, shot).is_some() {
            return true;
        }
        if shot {
            self.shots.push_back((key.into(), value.to_vec()));
            while self.shots.len() > SHOTS {
                self.shots.pop_front();
            }
        } else {
            self.files.push_back((key.into(), value.to_vec()));
            self.bytes += value.len();
            while self.bytes > MEMORY && self.files.len() > 1 {
                self.bytes -= self.files.pop_front().unwrap().1.len();
            }
        }
        true
    }
}

names! {
    pub enum MarketRefreshStep { Join, Wait, Read }
}

wire! {
    pub struct MarketFieldEdit {
        pub previous: bool,
        pub cut: Option<i64>,
        pub position: i64,
    }
    pub struct MarketAccessInput<'a> {
        pub address: &'a str,
        pub wallet: Option<&'a str>,
        pub admins: Vec<&'a str>,
        pub device: Option<&'a str>,
        pub key: &'a str,
        pub issued: Option<i64>,
        pub now: i64,
        pub lifetime: i64,
    }
    pub struct MarketRead {
        pub catalog: Option<String>,
        pub mark: Option<String>,
        pub keep: Option<String>,
        pub problem: Option<String>,
        pub withdrawals: Vec<String>,
        pub team: bool,
        pub check: bool,
        pub clear: bool,
    }
    pub struct MarketCopy {
        pub sha256: String,
        pub valid: bool,
    }
    pub struct MarketDisplay {
        pub entry: u32,
        pub pack: u32,
        pub newer: bool,
        pub first: bool,
    }
    pub struct MarketPaths {
        pub packages: String,
        pub drafts: String,
        pub draft_name: String,
        pub mine: String,
        pub catalog: String,
        pub verified: String,
    }
    pub struct MarketFile {
        pub path: String,
        pub size: i64,
        pub modified: i64,
    }
    pub struct MarketPicture {
        pub width: u32,
        pub height: u32,
    }
    pub struct MarketDraftPlan {
        pub id: String,
        pub text: String,
        pub files: Vec<Option<String>>,
    }
    pub struct MarketAdmin {
        pub visible: bool,
        pub refresh: bool,
        pub wait: i64,
    }
    pub struct MarketAccess {
        pub active: bool,
        pub changed: bool,
        pub renew: bool,
    }

}

fn strings(data: &Json, key: &str) -> Vec<String> {
    data.get(key).and_then(Json::list).unwrap_or_default().iter().filter_map(Json::str).map(Into::into).collect()
}
fn draft(raw: &str, dir: Option<&str>, separator: &str, fresh: &[bool]) -> Option<MarketDraftPlan> {
    let input = Json::read(raw)?;
    let id = input.get_str("packId").filter(|v| is_id(v))?;
    let (fields, files) = draft_fields(&input, dir, separator, fresh);
    Some(MarketDraftPlan { id: id.into(), text: fields.to_string(), files })
}
pub(super) fn draft_fields(input: &Json, dir: Option<&str>, separator: &str, fresh: &[bool]) -> (Json, Vec<Option<String>>) {
    let id = input.get_str("packId").unwrap_or_default();
    let mut out = Map::default();
    out.set("v", 1i64);
    out.set("packId", id);
    for key in ["name", "tagline", "description", "icon", "hue", "shelf"] {
        out.set(key, input.get_str(key));
    }
    out.set("labels", input.get("labels").and_then(Json::list).map(|_| strings(input, "labels")));
    for key in ["version", "whatsNew", "support"] {
        out.set(key, input.get_str(key));
    }
    let mut files = vec![];
    let mut shots = vec![];
    for (i, one) in input.get("shots").and_then(Json::list).unwrap_or_default().iter().filter(|it| it.map().is_some()).enumerate() {
        let mut shot = Map::default();
        let path = if let Some(keep) = one.get_str("keep") {
            shot.set("keep", keep);
            // A formerly saved draft may carry both fields. A kept shot
            // never causes a file to be written when saving again.
            if dir.is_none()
                && let Some(path) = one.get_str("path")
            {
                shot.set("path", path);
            }
            None
        } else if let Some(dir) = dir
            && fresh.get(i) == Some(&true)
        {
            Some(format!("{dir}{separator}shot-{i}.png"))
        } else {
            one.get_str("path").map(String::from)
        };
        if let Some(p) = &path {
            shot.set("path", p.as_str())
        }
        files.push(path);
        shots.push(Json::Map(shot));
    }
    out.set("shots", Json::List(shots));
    out.set("notes", input.get_str("notes").unwrap_or_default());
    out.set("list", input.get("list").and_then(Json::bool) != Some(false));
    out.set("agree", input.get("agree").and_then(Json::bool) == Some(true));
    let mut changed = strings(input, "changed");
    changed.sort_by(|a, b| units::order(a, b));
    changed.dedup();
    out.set("changed", changed);
    out.set("at", input.get("at").and_then(Json::whole).unwrap_or_default());
    (Json::Map(out), files)
}

calls! {
    now {
        pub fn market_paths(cache: &str, separator: &str) -> MarketPaths {
            let inside = |name| format!("{cache}{separator}{name}");
            MarketPaths {
                packages: inside("packages"), drafts: inside("drafts"), draft_name: "draft.json".into(),
                mine: inside("mine.json"), catalog: inside("catalog.json"), verified: inside("verified.json"),
            }
        }
        pub fn market_restore(keep: Option<&str>, path: Option<&str>, available: bool) -> String {
            if keep.is_some() { "keep" } else if path.is_some() && available { "read" } else { "skip" }.into()
        }
        pub fn market_add(busy: bool, present: Option<bool>, current: Option<bool>) -> String {
            match (busy,present,current) {
                (true,_,_) => "busy",
                (_,None,_) => "fetch",
                (_,Some(false),_) => "fetch_failed",
                (_,_,Some(true)) => "install",
                _ => "changed",
            }.into()
        }
        pub fn market_updates(ids: Vec<&str>, changed: Vec<&str>, listed: Vec<&str>) -> Vec<u32> {
            let changed: HashSet<_> = changed.into_iter().collect();
            let listed: HashSet<_> = listed.into_iter().collect();
            ids.into_iter().enumerate().filter_map(|(i,id)| (changed.contains(id) && listed.contains(id)).then_some(i as u32)).collect()
        }
        pub fn market_developer(id: &str, changed: Vec<&str>) -> Option<String> {
            changed.contains(&id).then(|| id.to_owned())
        }
        // Catalog entries and completed fetches use their last value for a repeated key.
        // The first displayed version wins the update lookup.
        pub fn market_display(shelf: Vec<MarketListing>, entries: Vec<MarketListing>, fetched: Vec<MarketCopy>) -> Vec<MarketDisplay> {
            let entries: HashMap<_,_> = entries.into_iter().enumerate().map(|(i,e)| ((e.id,e.version,e.sha256),i as u32)).collect();
            let packs: HashMap<_,_> = fetched.into_iter().enumerate().map(|(i,f)| (f.sha256, f.valid.then_some(i as u32))).collect();
            let mut shown = HashSet::new();
            shelf.into_iter().filter_map(|row| {
                let pack = (*packs.get(&row.sha256)?)?;
                let entry = *entries.get(&(row.id.clone(), row.version, row.sha256))?;
                Some(MarketDisplay {entry, pack, newer: row.newer, first: shown.insert(row.id)})
            }).collect()
        }
        pub fn market_live(hub: &str) -> String {
            asks::market_of(hub).into()
        }
        /// Flutter preserves selection, composing span and affinity on unmodified edits.
        pub fn market_field(text: &str, before: i64, collapsed: bool, composing: bool, position: i64, limit: i64) -> MarketFieldEdit {
            let most = limit.max(0) as usize;
            let exceeds = !composing && units::length(text) > most;
            let previous = exceeds && collapsed && before == limit;
            let cut = (exceeds && !previous).then(|| units::length(units::cut(text, most)) as i64);
            let position = cut.filter(|&n| position < 0 || position > n).unwrap_or(position);
            MarketFieldEdit { previous, cut, position }
        }
        pub fn market_refresh_step(running: bool, last: Option<i64>, now: i64, force: bool) -> MarketRefreshStep {
            if running { MarketRefreshStep::Join }
            else if market_refresh(last, now, force) { MarketRefreshStep::Read }
            else { MarketRefreshStep::Wait }
        }
        pub fn market_refresh(last: Option<i64>, now: i64, force: bool) -> bool {
            force || last.is_none_or(|time| now.saturating_sub(time) >= super::market::FRESH)
        }
        pub fn market_begin(started: bool, testing: bool, allowed: bool) -> bool {
            !started && !testing && allowed
        }
        pub fn market_loading(reading: bool, empty: bool, problem: bool) -> bool {
            reading && empty && !problem
        }
        /// The device supplies catalog bytes or a failure. An unchanged answer keeps the previous ETag.
        pub fn market_catalog(kept: &str, catalog: Option<&str>, mark: Option<&str>, error: Option<&str>, hub: &str, now: i64) -> MarketRead {
            let mut market = Market::open(Json::read(kept).as_ref());
            let new = catalog.and_then(Json::read).and_then(|it| Some((it.map()?.clone(), mark.map(String::from))));
            let written = new.is_some();
            market.listed(
                match error {
                    Some(why) => Err(why),
                    None => Ok(new),
                },
                now,
            );
            let data = market.to_keep();
            let clear = market.problem == Some("off");
            MarketRead {
                catalog: data.as_deref().and_then(Json::read).and_then(|it| it.get("catalog").map(Json::to_string)),
                mark: market.mark().map(String::from),
                keep: if written { data.clone() } else { None },
                problem: market.problem.map(String::from),
                withdrawals: asks::asked_what_is_withdrawn(hub).into_iter().map(Into::into).collect(),
                team: market.needs_team(),
                check: !clear && data.is_some(),
                clear,
            }
        }
        pub fn market_withdrawals(text: &str) -> bool {
            Json::read(text).is_some_and(|data| {
                ["revoked", "retired"]
                    .into_iter()
                    .any(|key| data.get(key).and_then(Json::list).is_some_and(|all| all.iter().any(|v| v.map().is_some())))
            })
        }
        pub fn market_marks(kept: &str) -> Vec<String> {
            let data = Json::read(kept).unwrap_or_default();
            if data.get("v").and_then(Json::whole) != Some(1) {
                return vec![];
            }
            let mut seen = HashSet::new();
            strings(&data, "ok").into_iter().filter(|it| seen.insert(it.clone())).collect()
        }
        pub fn market_save_marks(known: Vec<String>, added: Vec<String>) -> Option<String> {
            if added.is_empty() {
                return None;
            }
            let mut seen = HashSet::new();
            let marks: Vec<_> = known.into_iter().chain(added).filter(|it| seen.insert(it.clone())).collect();
            Some(json!({"v":1i64,"ok":marks}).to_string())
        }
        pub fn market_workers(count: u32) -> u32 {
            count.min(WORKERS)
        }
        pub fn market_matches(key: &str, bytes: &[u8]) -> bool {
            bytes.len() <= format::MOST && hash(bytes) == key
        }
        pub fn market_trim(files: Vec<MarketFile>, newest: &str) -> Vec<String> {
            let mut sized: Vec<_> = files.into_iter().filter(|f| !f.path.ends_with(".tmp") && f.size >= 0).collect();
            let mut total = sized.iter().map(|f| f.size).fold(0i64, i64::saturating_add);
            sized.sort_by_key(|f| f.modified);
            let mut drop = vec![];
            for f in sized {
                if total <= MEMORY as i64 || f.path == newest {
                    break;
                }
                drop.push(f.path);
                total -= f.size;
            }
            drop
        }
        pub fn market_limit() -> u32 {
            format::MOST as u32
        }
        pub fn market_current(id: &str, mine: &str, catalog: &str) -> Option<String> {
            for (text, key) in [(mine, "current"), (catalog, "version")] {
                let data = Json::read(text).unwrap_or_default();
                if let Some(version) = data
                    .get("plugins")
                    .and_then(Json::list)
                    .unwrap_or_default()
                    .iter()
                    .find(|it| it.get_str("id") == Some(id))
                    .and_then(|it| it.get_str(key))
                {
                    return Some(version.into());
                }
            }
            None
        }
        pub fn market_id(id: &str) -> bool {
            is_id(id)
        }
        pub fn market_draft(raw: &str, dir: Option<&str>, separator: &str, fresh: Vec<bool>) -> Option<MarketDraftPlan> {
            draft(raw, dir, separator, &fresh)
        }
        pub fn market_open_submission(status: &str) -> bool {
            matches!(status, "submitted" | "in_review" | "changes_requested")
        }
        pub fn market_supports(version: &str, format: &str, formats: Vec<&str>) -> bool {
            if formats.is_empty() { version == format } else { formats.contains(&version) }
        }
        pub fn market_team_plan(age: Option<i64>, force: bool) -> MarketAdmin {
            MarketAdmin { visible: age.is_some_and(|n| n < 60_000), refresh: force || age.is_none_or(|n| n >= 30_000), wait: 6 }
        }
        pub fn market_access(input: MarketAccessInput) -> MarketAccess {
            let MarketAccessInput { address, wallet, admins, device, key, issued, now, lifetime } = input;
            MarketAccess {
                active: wallet == Some(address) && admins.contains(&address),
                changed: device.is_some_and(|k| k != key),
                renew: issued.is_none_or(|at| now.saturating_sub(at) >= lifetime.saturating_sub(60_000)),
            }
        }
        pub fn market_time(now: i64, last: i64) -> i64 {
            now.max(last.saturating_add(1))
        }
        pub fn market_pictures(width: u32, height: u32, icon: bool, min: u32) -> Vec<MarketPicture> {
            if width == 0 || height == 0 {
                return vec![];
            }
            if icon {
                return [256, 192, 160, 128, 96, 64].into_iter().map(|n| MarketPicture { width: n, height: n }).collect();
            }
            let mut out = vec![];
            let mut tried = 0;
            for side in [2400, 1800, 1400, 1080, 800] {
                let scale = (side as f64 / width.max(height) as f64).min(1.);
                let w = (width as f64 * scale).round() as u32;
                let h = (height as f64 * scale).round() as u32;
                if w < min || h < min {
                    break;
                }
                if tried != w {
                    out.push(MarketPicture { width: w, height: h });
                    tried = w
                }
            }
            out
        }
        pub fn market_picture(bytes: &[u8], icon: bool, min: u32, max: u32, most: u32, chars: u32) -> bool {
            bytes.len() <= most as usize
                && png::is_within(bytes, min..=max)
                && (!icon || (png::size(bytes).is_some_and(|(w, h)| w == h) && base64::encode(bytes).len() <= chars as usize))
        }
        /// Review only plain, bounded eight-bit PNGs. No native device decoder sees a submitted picture.
        pub fn market_pixels(bytes: &[u8], most: u32) -> Option<Vec<u8>> {
            let (width, height) = png::size(bytes)?;
            let side = 1..=most.min(2400);
            if !side.contains(&width) || !side.contains(&height) || bytes.get(24) != Some(&8) || bytes.get(28) != Some(&0) {
                return None;
            }
            let decoded = image::load_from_memory_with_format(bytes, image::ImageFormat::Png).ok()?;
            if decoded.width() != width || decoded.height() != height {
                return None;
            }
            Some(decoded.into_rgba8().into_raw())
        }

    }
    turn {
        pub fn market_cached(core: &mut Core, key: &str, shot: bool) -> Option<Vec<u8>> {
            core.packs.store.get(key, shot)
        }
        pub fn market_hold(core: &mut Core, key: &str, shot: bool, bytes: &[u8]) -> bool {
            core.packs.store.put(key, shot, bytes)
        }
        pub fn market_finished(core: &mut Core) -> u32 {
            let remaining = &mut core.packs.store.pending;
            *remaining = remaining.saturating_sub(1);
            *remaining
        }
        pub fn market_next(core: &mut Core) -> Option<String> {
            core.packs.store.fetching.pop_front()
        }

    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn recorded_device_rules() {
        let all = Json::read(include_str!("../../vectors/market_device_v1.json")).unwrap();
        for row in all.list().unwrap() {
            let r = row.list().unwrap();
            match r[0].str().unwrap() {
                "refresh" => assert_eq!(market_refresh(Some(0), r[1].int().unwrap(), r[2].bool().unwrap()), r[3].bool().unwrap()),
                "problem" => {
                    let kept = if r[1].bool() == Some(true) { r#"{"catalog":{}}"# } else { "" };
                    assert_eq!(market_catalog(kept, None, None, r[2].str(), "", 0).problem.as_deref(), r[3].str());
                }
                "marks" => assert_eq!(market_marks(r[1].str().unwrap()), r[2].list().unwrap().iter().map(|it| it.str().unwrap()).collect::<Vec<_>>()),
                "draft" => assert_eq!(Json::read(&market_draft(r[1].str().unwrap(), None, "/", vec![]).unwrap().text).as_ref(), Some(&r[2])),
                _ => {}
            }
        }
    }
    #[test]
    fn cache_keeps_verified_pictures_by_recency() {
        let mut s = Store::default();
        assert!(!s.put("not-the-hash", true, b"no"));
        for n in 0..24 {
            assert!(s.put(&hash(&[n]), true, &[n]));
        }
        assert_eq!(s.get(&hash(&[0]), true), Some(vec![0]));
        assert!(s.put(&hash(&[24]), true, &[24]));
        assert_eq!(s.get(&hash(&[1]), true), None);
        let file = |path: &str, modified| MarketFile { path: path.into(), size: 40 << 20, modified };
        assert_eq!(market_trim(vec![file("new", 2), file("a", 0), file("b", 1)], "new"), ["a", "b"]);
    }
}

#[cfg(test)]
mod host_tests {
    use super::super::models::{MarketModel, MarketRole, market_listing_time, market_model, market_payload, market_role, market_upload};
    use super::*;
    use asks::MarketOp;

    fn strings(row: &Json) -> Vec<&str> {
        row.list().unwrap().iter().map(|s| s.str().unwrap()).collect()
    }

    #[test]
    fn released_market_state_and_requests() {
        let cases = Json::read(include_str!("../../vectors/market_state_v2.json")).unwrap();
        for case in cases.list().unwrap() {
            let row = case.list().unwrap();
            let flag = |i: usize| row[i].bool().unwrap();
            let got = match row[0].str().unwrap() {
                "updates" => {
                    Json::from(market_updates(strings(&row[1]), strings(&row[2]), strings(&row[3])).into_iter().map(i64::from).collect::<Vec<_>>())
                }
                "add" => Json::from(market_add(flag(1), Some(flag(2)), Some(flag(3)))),
                "restore" => Json::from(market_restore(row[1].str(), row[2].str(), flag(3))),
                "shot" => Json::read(&market_upload(row[1].str(), Some(vec![1, 2]))).unwrap(),
                "draftShot" => Json::read(&market_model(MarketModel::DraftShot, &row[1].to_string()).unwrap()).unwrap(),
                "submit" => {
                    let mut submission = row[1].clone().into_map();
                    submission.set("list", market_listing_time(row[1].get("list").unwrap().bool().unwrap()));
                    Json::Map(submission)
                }
                "show" => {
                    let item = |id: &str, v: &str, h: &str, newer| MarketListing { id: id.into(), version: v.into(), sha256: h.into(), newer };
                    let copy = |h: &str, valid| MarketCopy { sha256: h.into(), valid };
                    let view = market_display(
                        vec![item("x", "1", "a", false), item("x", "2", "b", true), item("x", "3", "c", false), item("missing", "4", "b", true)],
                        vec![item("x", "1", "a", false), item("x", "2", "b", false), item("x", "1", "a", false), item("x", "3", "c", false)],
                        vec![copy("a", true), copy("b", true), copy("c", true), copy("c", false)],
                    );
                    Json::List(view.into_iter().map(|r| json!([i64::from(r.pack), i64::from(r.entry), r.newer, r.first])).collect())
                }
                name => Json::read(&market_payload(MarketOp::named(name).unwrap(), &row[1].to_string())).unwrap(),
            };
            assert_eq!(&got, row.last().unwrap(), "{case}");
        }
        assert_eq!(market_role(MarketOp::SubmissionPackage), MarketRole::Submitting);
        assert_eq!(market_role(MarketOp::ReportPerson), MarketRole::Reporting);
        assert_eq!(market_role(MarketOp::Catalog), MarketRole::Open);
        assert_eq!(market_role(MarketOp::Decide), MarketRole::Reviewing);
    }
}
