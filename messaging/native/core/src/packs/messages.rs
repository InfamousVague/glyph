//! The registry asks about a slice of conversations together. The choices and texts belong to that one call.
use super::format::{self, Pack};
use super::run::{self, Chosen, Facts, Offer, Strain, Tags};
use super::tool::{Open, Playing, Pressed};
use crate::text::units;
use crate::{calls, wire};
use std::cell::RefCell;
use std::collections::VecDeque;
use std::rc::Rc;

crate::names! {
    pub enum PackBatch { Skip, Warm, All }
    pub enum PackVerb { Say, Copy, Write, Read, Move, Link }
}

wire! {
    pub struct PackCached {
        pub contacts: bool,
        pub choices: Vec<PackTag>,
        pub tags: Vec<PackTag>,
    }
    pub struct PackReuse {
        pub reuse: bool,
        pub store: bool,
        pub tags: Vec<PackTag>,
    }
    pub struct PackPress {
        pub verb: PackVerb,
        pub value: String,
        pub say: Option<String>,
    }
    /// The current grant, independent of the offer that produced the button.
    pub struct PackGate {
        pub verb: PackVerb,
        pub permissions: Vec<String>,
        pub offered: i64,
        pub thread: i64,
        pub tabs: Vec<String>,
        pub link: Option<String>,
        pub value: Option<String>,
        pub say: Option<String>,
    }
    pub struct PackGranted {
        pub recent: Option<PackRecent>,
        pub value: Option<String>,
        pub say: Option<String>,
    }
    pub struct PackRecent {
        pub said: Option<i64>,
        pub copied: Vec<i64>,
    }

    pub struct PackDisclosures {
        pub codes: Vec<String>,
        pub host: Option<String>,
        pub link: Option<String>,
        pub adds: Vec<PackField>,
    }
    pub struct PackField {
        pub name: String,
        pub value: String,
    }
    pub struct PackPlayer {
        pub title: String,
        pub artist: String,
        pub playing: bool,
        pub live: bool,
        pub waiting: i64,
    }
    pub struct PackPage {
        pub kept: Vec<PackField>,
        pub lines: Vec<PackField>,
        pub previews: Vec<String>,
        pub copy: Option<String>,
    }
    pub struct PackText {
        pub thread: i64,
        pub senders: Vec<String>,
        pub text: String,
        pub contact: bool,
        pub contacts: bool,
        pub own: Option<bool>,
        pub group: bool,
        pub encrypted: bool,
        pub network: Option<String>,
        pub waiting: bool,
    }
    pub struct PackTag {
        pub name: String,
        pub detail: Option<String>,
    }
    pub struct PackOffer {
        pub action: String,
        pub copies: Option<String>,
    }
    pub struct PackLook {
        pub section: String,
        pub value: Option<String>,
        pub caption: Option<String>,
        pub face: Option<String>,
        pub color: Option<u32>,
        pub end: Option<PackOffer>,
        pub word: Option<PackOffer>,
        pub tap: Option<PackOffer>,
    }
    /// An already classified text, for a particular menu or row.
    pub struct PackPlace {
        pub tags: Vec<PackTag>,
        pub menu: Option<String>,
        pub place: Option<String>,
    }
    pub struct PackResult {
        pub seen: bool,
        pub tags: Vec<PackTag>,
        pub sections: Vec<String>,
        pub card: Option<String>,
        pub offers: Vec<PackOffer>,
        pub rows: Vec<PackLook>,
        pub read: bool,
        pub mute: bool,
    }
    /// A pack's recent cost, in microseconds.
    pub struct PackCost {
        pub second: Option<i64>,
        pub spent: i64,
        pub texts: i64,
        pub struck: bool,
        pub strikes: Vec<i64>,
        pub again: bool,
        pub pause: bool,
    }
}

impl From<PackText> for Facts {
    fn from(it: PackText) -> Self {
        Self {
            thread: it.thread,
            senders: it.senders,
            text: it.text,
            is_contact: it.contact,
            knows_contacts: it.contacts,
            is_own: it.own,
            is_group: it.group,
            is_encrypted: it.encrypted,
            network: it.network,
            has_code_waiting: it.waiting,
        }
    }
}

impl From<Offer> for PackOffer {
    fn from(it: Offer) -> Self {
        Self { action: it.action, copies: it.copies }
    }
}

/// Only the checked program is reused, never a text, tag, decision or choice. A miss asks for the package again.
pub(super) fn program(digest: &str, bytes: Option<&[u8]>) -> Option<Rc<Pack>> {
    thread_local! {
        static PROGRAMS: RefCell<VecDeque<(String, Rc<Pack>)>> = const { RefCell::new(VecDeque::new()) };
    }
    PROGRAMS.with_borrow_mut(|all| {
        if let Some((_, program)) = all.iter().find(|(key, _)| key == digest) {
            return Some(program.clone());
        }
        let checked = format::read(bytes?, format::Asked::default());
        let (_, key) = checked.canonical?;
        if key != digest {
            return None;
        }
        let pack = Rc::new(checked.pack?);
        if all.len() >= 16 {
            all.pop_front();
        }
        all.push_back((key, pack.clone()));
        Some(pack)
    })
}

fn evaluate(pack: &Pack, prefs: &Chosen, facts: Facts, given: Option<&Tags>, menu: Option<&str>, place: Option<&str>) -> PackResult {
    let found;
    let tags = match given {
        Some(tags) => tags,
        None => {
            found = run::tags(pack, &facts, prefs);
            &found
        }
    };
    let can = facts.may_be_moved();
    let sections = pack
        .rules()
        .into_iter()
        .flat_map(|r| &r.sections)
        .filter(|s| can && run::holds(pack, Some(&s.takes), &facts, tags, prefs, None))
        .map(|s| s.key.clone())
        .collect();
    let offers = menu.into_iter().flat_map(|slot| run::buttons(pack, slot, &facts, tags, prefs, place)).map(Into::into).collect();
    let rows = pack
        .rules()
        .into_iter()
        .flat_map(|r| &r.sections)
        .filter(|s| can && s.row.is_some())
        .filter_map(|s| {
            let it = run::look(pack, &s.key, &facts, tags, prefs)?;
            let (face, color) = it.face.unzip();
            Some(PackLook {
                section: s.key.clone(),
                value: it.value,
                caption: it.caption,
                face,
                color,
                end: it.end.map(Into::into),
                word: it.word.map(Into::into),
                tap: it.tap.map(Into::into),
            })
        })
        .collect();
    let coming = place.map(|section| run::coming(pack, &facts, tags, section, prefs)).unwrap_or_default();
    PackResult {
        seen: facts.is_for_packs(),
        tags: tags.listed(pack).into_iter().map(|(name, detail)| PackTag { name, detail }).collect(),
        sections,
        card: run::card(pack, &facts, tags).map(Into::into),
        offers,
        rows,
        read: coming.marks_read,
        mute: coming.mutes,
    }
}

/// Translate the stable consent lines into ordered slots for localized display.
/// Retain the exact wire order within a group; the tab group precedes filters.
fn disclosures(lines: Vec<String>) -> PackDisclosures {
    let has = |name: &str| lines.iter().any(|line| line == name);
    let values = |prefix: &str| lines.iter().filter_map(|line| line.strip_prefix(prefix)).collect::<Vec<_>>();
    let mut adds = vec![];
    let mut add = |name: &str, value: &str| adds.push(PackField { name: name.into(), value: value.into() });
    let host = values("pictures ").first().and_then(|v| v.split_whitespace().next()).map(str::to_owned);
    let link = values("texts.link ").first().map(|s| (*s).to_owned());
    if let Some(spaces) = values("spaces ").first() {
        add("spaces", spaces);
    } else if let Some(kind) = ["core drop", "core sharelocation", "core vault", "effects"].into_iter().find(|k| has(k)) {
        add(kind, "");
    } else if host.is_some() {
        add("pictures", "");
    } else {
        for slot in values("tool.in ") {
            add("tool.in", slot);
        }
        for count in values("tool.sounds ") {
            add("tool.sounds", count);
        }
        if has("tool.music") {
            add("tool.music", "");
        }
        if has("form") {
            add("form", "");
        }
        for field in values("form.field ") {
            let mut fields = field.splitn(3, ' ');
            if let (Some(kind), Some(required), Some(label)) = (fields.next(), fields.next(), fields.next()) {
                add("form.field", &format!("{label} · {kind} · {required}"));
            }
        }
        if has("texts.card") {
            add("texts.card", "");
        }
        for label in values("texts.tab ") {
            add("texts.tab", label);
        }
        for label in values("texts.filter ") {
            add("texts.filter", label);
        }
        for slot in ["texts.in list.conversation.menu", "texts.in conversation.header", "texts.in conversation.message.menu"] {
            if has(slot) {
                add(slot, "");
            }
        }
        for effect in values("texts.come ") {
            if effect == "elsewhere" {
                add("elsewhere", "");
            } else if let Some((kind @ ("markread" | "mute"), label)) = effect.split_once(' ') {
                add(kind, label);
            }
        }
        if has("settings") {
            add("settings", "");
        }
    }
    let mut codes = lines;
    for prefix in ["spaces", "pictures", "tool.sounds"] {
        if codes.iter().any(|line| line.strip_prefix(prefix).is_some_and(|detail| detail.starts_with(' '))) {
            codes.push(prefix.into());
        }
    }
    PackDisclosures { codes, host, link, adds }
}

calls! {
    now {
        /// Compile on a single message before measuring the remainder of a batch.
        pub fn pack_batch(paused: bool, compiled: bool, count: u32) -> PackBatch {
            match count {
                0 => PackBatch::Skip,
                _ if paused => PackBatch::Skip,
                2.. if !compiled => PackBatch::Warm,
                _ => PackBatch::All,
            }
        }
        /// Only an unscoped rendering of the same facts may reuse a result.
        /// Pass the program its own unqualified tags, never another plugin's.
        pub fn pack_reuse(plugin: &str, contacts: bool, choices: Vec<PackTag>, given: PackPlace, cached: Option<PackCached>) -> PackReuse {
            let store = given.menu.is_none() && given.place.is_none();
            let prefix = format!("{plugin}.");
            let mut tags: Vec<_> = given.tags.into_iter().filter(|tag| tag.name.starts_with(&prefix)).collect();
            let reuse = store && cached.is_some_and(|previous| {
                previous.contacts == contacts && previous.choices == choices && previous.tags.len() == tags.len()
                    && previous.tags.iter().all(|tag| tags.contains(tag))
            });
            for tag in &mut tags {
                tag.name.drain(..prefix.len());
            }
            PackReuse { reuse, store, tags }
        }
        /// What this copy can do here, in the order to show it before consent.
        pub fn pack_lines(digest: &str, package: Option<&[u8]>, phone: bool) -> Option<Vec<String>> {
            let pack = program(digest, package)?;
            Some(super::reach::lines(&pack, phone))
        }
        pub fn pack_disclosures(digest: &str, package: Option<&[u8]>, phone: bool) -> Option<PackDisclosures> {
            pack_lines(digest, package, phone).map(disclosures)
        }
        /// The command for an offered button. Check the text again at the moment of the press.
        pub fn pack_button(digest: &str, package: Option<&[u8]>, offer: PackOffer, text: PackText) -> Option<PackPress> {
            use run::Press;
            let pack = program(digest, package)?;
            let offer = Offer { action: offer.action, copies: offer.copies };
            let (verb, value, say) = match run::button(&pack, &offer, &text.into())? {
                Press::Say(it) => (PackVerb::Say, it, None),
                Press::Copy(it, say) => (PackVerb::Copy, it, say),
                Press::Write(it) => (PackVerb::Write, it, None),
                Press::MarkRead => (PackVerb::Read, String::new(), None),
                Press::Move(it) => (PackVerb::Move, it, None),
                Press::Open(it) => (PackVerb::Link, it, None),
            };
            Some(PackPress { verb, value, say })
        }
        /// A successful dispatch alone may spend a copy or toast allowance.
        pub fn pack_gate(gate: PackGate, had: Option<PackRecent>, now: i64) -> Option<PackGranted> {
            use PackVerb::*;
            let may = |name: &str| gate.permissions.iter().any(|it| it == name);
            let here = gate.thread == gate.offered;
            let mut recent = None;
            let mut say = None;
            let value = match gate.verb {
                Say | Copy => {
                    let copy = gate.verb == Copy;
                    if copy && !may("copy") { return None; }
                    let value = gate.value.as_deref()?;
                    recent = Some(pack_spoke(had, copy, now)?);
                    say = gate.say.as_deref().map(|words| units::cut(words, 80).to_owned());
                    Some(units::cut(value, if copy { 200 } else { 80 }).to_owned())
                }
                Write if may("write") => Some(units::cut(gate.value.as_deref()?, 300).to_owned()),
                Read if here && may("markread") => None,
                Move if here && may("move") && gate.value.as_ref().is_none_or(|id| gate.tabs.contains(id)) => gate.value,
                Link if may("links") && gate.link.is_some() && gate.link == gate.value => gate.value,
                _ => return None,
            };
            Some(PackGranted { recent, value, say })
        }
        /// Copy and toast limits are shared across a pack's buttons and its open pages.
        pub fn pack_spoke(had: Option<PackRecent>, copy: bool, now: i64) -> Option<PackRecent> {
            let mut seen = had.map(|it| run::Lately { said: it.said, copied: it.copied }).unwrap_or_default();
            seen.allow(now, copy).then_some(PackRecent { said: seen.said, copied: seen.copied })
        }

        /// A tool's values live only as long as its page. Its named fields and what a press may do are checked here.
        pub fn pack_page(
            digest: &str,
            package: Option<&[u8]>,
            kept: Vec<PackField>,
            edit: Option<PackField>,
            press: Option<u32>,
            player: Option<PackPlayer>,
        ) -> Option<PackPage> {
            let pack = program(digest, package)?;
            let format::Does::Tool(tool) = &pack.does else {
                return None;
            };
            let mut page = Open::new(tool);
            page.restore(kept.into_iter().map(|it| (it.name, it.value)));
            if let Some(it) = edit {
                page.edit(&it.name, &it.value);
            }
            if let Some(it) = player {
                page.hear(Playing {
                    title: it.title,
                    artist: it.artist,
                    is_playing: it.playing,
                    is_live: it.live,
                    waiting: it.waiting,
                });
            }
            let copy = match press.and_then(|button| page.press(button as usize)) {
                Some(Pressed::Copy(text)) => Some(text),
                _ => None,
            };
            let kept = page.kept().map(|(name, value)| PackField { name, value }).collect();
            let lines = page.lines().into_iter().map(|(name, value)| PackField { name: name.into(), value }).collect();
            Some(PackPage { kept, lines, previews: page.previews(), copy })
        }
        /// Whether packs may see this text and, if asked, act on it.
        pub fn pack_allows(text: PackText, act: bool) -> bool {
            let facts = Facts::from(text);
            if act { facts.may_be_moved() } else { facts.is_for_packs() }
        }
        /// A batch for one checked program. A menu or row uses tags already held by the list.
        pub fn pack_run(
            digest: &str,
            package: Option<&[u8]>,
            choices: Vec<PackTag>,
            texts: Vec<PackText>,
            at: Option<PackPlace>,
        ) -> Option<Vec<PackResult>> {
            let pack = program(digest, package)?;
            let prefs = Chosen::of(&pack, |key| choices.iter().find(|it| it.name == key)?.detail.clone());
            let (tags, menu, place) = match at {
                Some(at) => (Some(at.tags), at.menu, at.place),
                None => (None, None, None),
            };
            let tags = tags.map(|all| Tags(all.into_iter().map(|it| (it.name, it.detail)).collect()));
            Some(
                texts
                    .into_iter()
                    .map(|text| {
                        evaluate(&pack, &prefs, text.into(), tags.as_ref(), menu.as_deref(), place.as_deref())
                    })
                    .collect(),
            )
        }
        /// Accounts for time spent on a pack after its first run. A slow text is tried twice before it counts.
        pub fn pack_cost(had: Option<PackCost>, at: i64, took: i64, count: u32, again: Option<i64>) -> PackCost {
            let mut strain = had
                .map(|it| Strain {
                    second: it.second,
                    spent: it.spent,
                    texts: it.texts,
                    is_struck: it.struck,
                    strikes: it.strikes,
                })
                .unwrap_or_default();
            let again = if let Some(again) = again {
                strain.took_many_again(at, again, took, i64::from(count.max(1)));
                false
            } else if count <= 1 {
                strain.took(at, took)
            } else {
                strain.took_many(at, took, i64::from(count))
            };
            PackCost {
                second: strain.second,
                spent: strain.spent,
                texts: strain.texts,
                struck: strain.is_struck,
                pause: strain.is_too_much(),
                strikes: strain.strikes,
                again,
            }
        }
    }
}

#[cfg(test)]
mod cache_tests {
    use super::*;
    use crate::json::Json;
    #[test]
    fn grants_match_host_permissions_and_utf16_limits() {
        let data = Json::read(include_str!("../../vectors/plugin_gate_v3.json")).unwrap();
        use PackVerb::*;
        let mut gate =
            PackGate { verb: Read, permissions: vec![], offered: 1, thread: 1, tabs: vec!["mine".into()], link: None, value: None, say: None };
        for (i, row) in data.get("gates").unwrap().list().unwrap().iter().enumerate() {
            let bit = |n: usize| i & (1usize << n) != 0;
            gate.permissions = if bit(0) { vec!["markread".into(), "move".into(), "links".into()] } else { vec![] };
            gate.thread = if bit(1) { 1 } else { 2 };
            let read = pack_gate(gate.clone(), None, 0).is_some();
            let tab = bit(2).then(|| if bit(3) { "other".into() } else { "mine".into() });
            let moving = pack_gate(PackGate { verb: Move, value: tab, ..gate.clone() }, None, 0).is_some();
            let link = bit(4).then(|| "https://first".into());
            let value = Some(if bit(1) { "https://first".into() } else { "https://elsewhere".into() });
            let open = pack_gate(PackGate { verb: Link, link, value, ..gate.clone() }, None, 0).is_some();
            assert_eq!(Json::from(vec![read, moving, open]), *row);
        }
        gate.permissions = vec!["copy".into(), "write".into()];
        for (row, verb) in data.get("cut").unwrap().list().unwrap().iter().zip([Say, Copy, Write]) {
            let [n, expected] = row.list().unwrap() else { panic!() };
            let value = Some(format!("{}😀a", "x".repeat(n.int().unwrap() as usize - 1)));
            let granted = pack_gate(PackGate { verb, value, ..gate.clone() }, None, 0).unwrap();
            assert_eq!(Some(units::length(&granted.value.unwrap()) as i64), expected.int());
        }
    }

    #[test]
    fn disclosure_order_and_arguments_match_the_host() {
        let data = Json::read(include_str!("../../vectors/plugin_labels_v3.json")).unwrap();
        for row in data.list().unwrap() {
            let [lines, labels] = row.list().unwrap() else { panic!() };
            let got = disclosures(lines.list().unwrap().iter().map(|s| s.str().unwrap().into()).collect());
            let mut i = 0;
            for field in got.adds {
                let n = match field.name.as_str() {
                    "core drop" => 3,
                    "core vault" | "core sharelocation" | "pictures" => 2,
                    _ => 1,
                };
                let label = labels.list().unwrap()[i].str().unwrap();
                assert!(label.contains(&field.value));
                i += n;
            }
            assert_eq!(i, labels.list().unwrap().len());
        }
        let details = disclosures(vec!["pictures example.com My Plugin".into()]);
        assert_eq!(details.host.as_deref(), Some("example.com"));
        assert!(details.codes.iter().any(|name| name == "pictures"));
    }

    #[test]
    fn warmup_and_rendering_replay_dart_results() {
        let data = Json::read(include_str!("../../vectors/plugin_tools_v3.json")).unwrap();
        for (i, expected) in data.get("batch").unwrap().list().unwrap().iter().enumerate() {
            assert_eq!(Some(pack_batch(i & 1 != 0, i & 2 != 0, (i >> 2) as u32)), PackBatch::named(expected.str().unwrap()));
        }
        for (i, expected) in data.get("cache").unwrap().list().unwrap().iter().enumerate() {
            let bit = |n: usize| i & (1usize << n) != 0;
            let tag = |name: &str, detail: &str| PackTag { name: name.into(), detail: Some(detail.into()) };
            let previous = bit(2).then(|| PackCached {
                contacts: bit(3),
                choices: if bit(4) { vec![] } else { vec![tag("k", "v")] },
                tags: if bit(5) { vec![tag("p.code", if bit(6) { "a" } else { "b" })] } else { vec![] },
            });
            let given = PackPlace {
                tags: vec![tag("p.code", "a"), tag("other.secret", "c")],
                menu: bit(0).then(String::new),
                place: bit(1).then(String::new),
            };
            let plan = pack_reuse("p", true, vec![], given, previous);
            assert_eq!(Json::from(vec![plan.reuse, plan.store]), *expected);
            assert_eq!(plan.tags, vec![tag("code", "a")]);
        }
    }
}
