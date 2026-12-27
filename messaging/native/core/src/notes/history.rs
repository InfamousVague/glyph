//! Notes on this account share a graph of saves. Keep the most recent 600 names and 24 earlier texts.
use super::{Json, hex, lines, sha256, units};
use crate::json;
use std::collections::{HashMap, HashSet};

#[derive(Clone)]
struct Version {
    id: String,
    parents: Vec<String>,
    depth: i64,
    at: i64,
    text: Option<String>,
}

impl Version {
    fn read(body: &Json) -> Option<Self> {
        let id = body.get_str("i")?.to_owned();
        let parents = body.get("p")?.list()?.iter().map(|v| v.str().map(str::to_owned)).collect::<Option<Vec<_>>>()?;
        let depth = body.get("g")?.int()?;
        if depth < 0 || parents.contains(&id) {
            return None;
        }
        let at = body.get("at")?.int()?;
        let text = body.maybe_str("t")?;
        Some(Self { id, parents, depth, at, text })
    }

    fn kept(&self, words: bool) -> Json {
        json!({"i": self.id.as_str(), "p": self.parents.clone(), "g": self.depth, "at": self.at}).and("t", self.text.as_deref().filter(|_| words))
    }

    fn order(&self, other: &Self) -> std::cmp::Ordering {
        self.depth.cmp(&other.depth).then_with(|| units::order(&self.id, &other.id))
    }
}

#[derive(Default)]
pub(super) struct History {
    versions: Vec<Version>,
    index: HashMap<String, usize>,
    pub head: Option<String>,
}

#[derive(Default)]
pub(super) struct Heard {
    pub tell: Option<Json>,
    pub answer: Option<Json>,
    pub ask: bool,
}

impl History {
    pub fn read(raw: &Json) -> Self {
        let mut history = Self::default();
        for v in raw.get("versions").and_then(Json::list).unwrap_or_default().iter().filter_map(Version::read) {
            history.put(v);
        }
        history.head = raw.get_str("head").filter(|id| history.get(id).is_some_and(|v| v.text.is_some())).map(String::from);
        history
    }

    pub fn kept(&self) -> Json {
        json!({"head": self.head.as_deref().map_or(Json::Null, Json::from), "versions": self.versions.iter().map(|v| v.kept(true)).collect::<Vec<_>>()})
    }

    pub fn text(&self) -> &str {
        self.head.as_deref().and_then(|id| self.get(id)).and_then(|v| v.text.as_deref()).unwrap_or_default()
    }

    fn get(&self, id: &str) -> Option<&Version> {
        self.versions.get(*self.index.get(id)?)
    }

    fn put(&mut self, v: Version) {
        if let Some(i) = self.index.get(&v.id) {
            if self.versions[*i].text.is_none() {
                self.versions[*i] = v;
            }
        } else {
            self.index.insert(v.id.clone(), self.versions.len());
            self.versions.push(v);
        }
    }

    fn known(&mut self, mut v: Version) {
        if self.index.contains_key(&v.id) {
            return;
        }
        v.text = None;
        self.put(v);
    }

    pub fn trim(&mut self) {
        if self.versions.len() <= 24 {
            return;
        }
        let mut order: Vec<_> = (0..self.versions.len()).collect();
        order.sort_by(|&i, &j| self.versions[j].order(&self.versions[i]));
        let mut words = 0;
        for (place, i) in order.into_iter().enumerate() {
            let version = &mut self.versions[i];
            if Some(&version.id) == self.head.as_ref() {
                continue;
            }
            if place >= 600 {
                self.index.remove(&version.id);
            } else if version.text.is_some() {
                words += 1;
                if words > 24 {
                    version.text = None;
                }
            }
        }
        self.versions.retain(|v| self.index.contains_key(&v.id));
        for (i, v) in self.versions.iter().enumerate() {
            self.index.insert(v.id.clone(), i);
        }
    }

    fn ancestors(&self, id: &str) -> HashSet<String> {
        let mut known = HashSet::new();
        let mut stack = vec![id];
        while let Some(next) = stack.pop() {
            if known.insert(next.to_owned())
                && let Some(version) = self.get(next)
            {
                stack.extend(version.parents.iter().map(String::as_str));
            }
        }
        known
    }

    fn whole(&self, v: &Version, hand_over: bool) -> Json {
        let mut behind = Vec::new();
        let mut seen = HashSet::new();
        let mut stack = vec![v.id.as_str()];
        while let Some(next) = stack.pop() {
            if seen.insert(next)
                && let Some(version) = self.get(next)
            {
                if version.id != v.id {
                    behind.push(version);
                }
                stack.extend(version.parents.iter().map(String::as_str));
            }
        }
        behind.sort_by_key(|v| std::cmp::Reverse(v.depth));
        let known = behind.into_iter().take(600).map(|v| v.kept(false)).collect::<Vec<_>>();
        json!({"k": "w", "i": v.id.as_str(), "p": v.parents.clone(), "g": v.depth, "at": v.at,
            "t": v.text.as_deref().unwrap_or_default(), "h": known})
        .and("n", hand_over.then_some(true))
    }

    fn message(&self, v: &Version) -> Json {
        let changes = if let Some(first) = v.parents.first() {
            let Some(base) = self.get(first).and_then(|p| p.text.as_deref()) else { return self.whole(v, false) };
            lines::changes(base, v.text.as_deref().unwrap_or_default())
        } else {
            Vec::new()
        };
        let edits = changes.into_iter().map(|(at, drop, put)| json!([at as i64, drop as i64, put])).collect::<Vec<_>>();
        json!({"k": "v", "i": v.id.as_str(), "p": v.parents.clone(), "g": v.depth, "at": v.at, "d": edits})
            .and("t", v.text.as_deref().filter(|_| v.parents.is_empty()))
    }

    pub fn write(&mut self, text: &str, at: i64, id: &str) -> Option<Json> {
        if self.text() == text {
            return None;
        }
        let depth = self.head.as_deref().and_then(|h| self.get(h)).map_or(0, |v| v.depth.saturating_add(1));
        let v = Version { id: id.into(), parents: self.head.iter().cloned().collect(), depth, at, text: Some(text.into()) };
        let message = self.message(&v);
        self.head = Some(id.into());
        self.put(v);
        Some(message)
    }

    pub fn hear(&mut self, body: &Json) -> Option<Heard> {
        let mut result = Heard::default();
        let hand_over = body.get("n").and_then(Json::bool) == Some(true);
        let mut v = match body.get_str("k")? {
            "q" => {
                if let Some(mine) = self.head.as_deref().and_then(|id| self.get(id))
                    && body.get_str("h") != Some(mine.id.as_str())
                {
                    result.answer = Some(self.whole(mine, false));
                }
                return Some(result);
            }
            "w" => {
                let v = Version::read(body)?;
                v.text.as_ref()?;
                for old in body.get("h")?.list()?.iter().filter_map(Version::read) {
                    self.known(old);
                }
                v
            }
            "v" => {
                let mut v = Version::read(body)?;
                let changes: Vec<lines::Change> = serde_json::from_str(&body.get("d")?.to_string()).ok()?;
                let mut end = 0;
                for (at, drop, _) in &changes {
                    if *at < end {
                        return None;
                    }
                    end = at.checked_add(*drop)?;
                }
                if v.parents.is_empty() {
                    v.text.as_ref()?;
                }
                if let Some(had) = self.get(&v.id).filter(|old| old.text.is_some()) {
                    v = had.clone();
                } else if let Some(parent) = v.parents.first() {
                    v.text = self.get(parent).and_then(|base| lines::apply(base.text.as_deref()?, &changes));
                }
                if v.text.is_none() || v.parents.iter().any(|p| !self.index.contains_key(p)) {
                    self.put(v);
                    result.ask = true;
                    return Some(result);
                }
                v
            }
            _ => return None,
        };
        if let Some(had) = self.get(&v.id).filter(|old| old.text.is_some()) {
            v = had.clone();
        }
        self.put(v.clone());
        let Some(mine) = self.head.as_deref().and_then(|id| self.get(id)) else {
            self.head = Some(v.id);
            return Some(result);
        };
        if mine.id == v.id {
            return Some(result);
        }
        let a = self.ancestors(&mine.id);
        if a.contains(&v.id) {
            result.answer = Some(self.whole(mine, false));
            return Some(result);
        }
        let b = self.ancestors(&v.id);
        let ours = a.iter().filter(|id| !id.starts_with('+')).collect::<HashSet<_>>();
        let theirs = b.iter().filter(|id| !id.starts_with('+')).collect::<HashSet<_>>();
        if ours.is_superset(&theirs) {
            if ours.len() == theirs.len() && units::order(&v.id, &mine.id).is_gt() {
                self.head = Some(v.id);
            } else {
                result.answer = Some(self.message(mine));
            }
        } else if theirs.is_superset(&ours) {
            self.head = Some(v.id);
        } else {
            let shared = a.intersection(&b).filter_map(|id| self.get(id)).filter(|v| v.text.is_some()).max_by(|x, y| x.order(y));
            if shared.is_none() && !hand_over && !a.is_disjoint(&b) {
                result.answer = Some(self.whole(mine, true));
                return Some(result);
            }
            let x = mine.text.as_deref()?;
            let y = v.text.as_deref()?;
            let base = shared.and_then(|s| s.text.clone()).unwrap_or_else(|| lines::shared(x, y));
            let (new, old) = if mine.at.cmp(&v.at).then_with(|| units::order(&mine.id, &v.id)).is_gt() { (x, y) } else { (y, x) };
            let text = lines::merge(&base, new, old, shared.is_none());
            let mut parents = vec![mine.id.clone(), v.id.clone()];
            parents.sort_by(|x, y| units::order(x, y));
            let hash = sha256(format!("{}\0{text}", parents.join("+")).as_bytes());
            let id = format!("+{}", &hex(&hash)[..24]);
            let merge = Version { id, parents, text: Some(text), depth: mine.depth.max(v.depth).saturating_add(1), at: mine.at.max(v.at) };
            if self.get(&merge.id).is_none_or(|v| v.text.is_none()) {
                result.tell = Some(self.message(&merge));
            }
            self.head = Some(merge.id.clone());
            self.put(merge);
        }
        Some(result)
    }
}
