//! A pack: one JSON file that says what a plugin does, and does nothing by itself. It is read by its exact bytes and
//! checked whole; every fault is told by a code and by where it is, and only one without any is a pack.
//!
//! The rules for texts are read in [`super::rules`], the other parts in [`super::parts`].
use super::names::{HUES, LABELS, SHELVES, app_version, is_address, is_apps_id, is_apps_name, is_developer, is_example, is_icon, is_id, is_key};
use super::names::{listed, support, version};
use super::parts::{self, CORE, EFFECTS, Effects, FORM, FORMAT, Form, PICTURES_SINCE, Pictures, TEXTS, Tool, bytes_of};
use super::png;
use super::rules::Rules;
use super::words::{is_plain, runs};
use crate::crypto::sha256;
use crate::files::{hex, is_hex};
use crate::json::{Json, Map};
use crate::text::units;
use std::collections::HashSet;

/// The most bytes of a pack, and how deep its lists and maps may lie in one another.
pub const MOST: usize = 262_144;
const DEEPEST: usize = 8;
/// How many faults are told. A stranger's file could have as many as letters.
const TOLD: usize = 99;

/// What a pack may ask for. Those with a dot in their names came with [`FORMAT`]: a pack of an older one has some of them
/// without asking.
#[rustfmt::skip]
pub const PERMISSIONS: [&str; 15] = [
    "sort", "move", "markread", "mute", "copy", "write", "links", "sms.read", "ui.card", "ui.tool", "call.sounds", "call.music", "call.dj",
    "ui.spaces", "mcp.images",
];

/// A fault, or something to look at twice.
#[derive(Clone, Debug, PartialEq)]
pub struct Issue {
    pub code: &'static str,
    /// Where it is, from the top: `rules.tags[0].any[2]`. Empty for the whole file.
    pub path: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Pack {
    pub id: String,
    pub version: String,
    pub name: String,
    pub tagline: String,
    pub description: String,
    pub symbol: String,
    pub hue: String,
    pub icon: Option<Vec<u8>>,
    pub developer: Option<String>,
    pub links: Vec<String>,
    pub permissions: Vec<&'static str>,
    pub settings: Vec<Setting>,
    pub does: Does,
    /// All it says, as it was written.
    pub json: Json,
}

/// What a pack is for: one thing.
#[derive(Clone, Debug, PartialEq)]
pub enum Does {
    Texts(Rules),
    Form(Form),
    Tool(Box<Tool>),
    Spaces(Vec<String>),
    Pictures(Box<Pictures>),
    Effects(Effects),
    /// It switches on what the app has already.
    Core,
}

impl Pack {
    /// The id the list of plugins has it under.
    pub fn listed(&self) -> String {
        listed(&self.id)
    }
    /// Whether it is in the format in which a pack asks for all it does.
    pub fn asks_for_all(&self) -> bool {
        self.json.get_str("format") == Some(FORMAT)
    }
    /// Its rules for texts; none for a pack that sees no text.
    pub fn rules(&self) -> Option<&Rules> {
        if let Does::Texts(rules) = &self.does { Some(rules) } else { None }
    }
    pub fn setting(&self, key: &str) -> Option<&Setting> {
        self.settings.iter().find(|one| one.key.as_deref() == Some(key))
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Setting {
    /// None for a note and a heading.
    pub key: Option<String>,
    pub label: String,
    pub kind: Kind,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Kind {
    /// On from the start, or not.
    Toggle(bool),
    /// One of these values, and the one it is from the start.
    Choice(Vec<String>, String),
    /// Words the person types.
    Words,
    Note,
}

/// For what a pack is checked.
#[derive(Clone, Copy, Debug, Default)]
pub struct Asked<'a> {
    /// The app's version; empty where the one a pack needs is not to be looked at.
    pub app: &'a str,
    /// Whether it is to be sent in, which takes a picture, a developer and where to get help.
    pub to_send: bool,
}

/// What came of reading a file.
#[derive(Clone, Debug, Default)]
pub struct Checked {
    /// None where anything is wrong.
    pub pack: Option<Pack>,
    /// What is wrong; of a pack that is none, what is to be looked at twice.
    pub issues: Vec<Issue>,
    /// How many more faults there are than are told.
    pub more: usize,
    /// The bytes that are signed, and their hash, wherever the file could be written so.
    pub canonical: Option<(Vec<u8>, String)>,
}

/// What a file says, or the code of why nothing can be told of it. Looked at before anything is made of it.
pub fn json(bytes: &[u8]) -> Result<Json, &'static str> {
    if bytes.len() > MOST {
        return Err("too_large");
    }
    // Some editors begin a file with a mark.
    let bytes = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes);
    if deepest(bytes) > DEEPEST {
        return Err("too_deep");
    }
    let text = std::str::from_utf8(bytes).map_err(|_| "bad_utf8")?;
    Json::read(text).ok_or("bad_json")
}

/// Reads a file as a pack.
pub fn read(bytes: &[u8], asked: Asked) -> Checked {
    let json = match json(bytes) {
        Ok(json) => json,
        Err(code) => return Checked { issues: vec![Issue { code, path: String::new() }], ..Checked::default() },
    };
    let mut check = Check { asked, ..Check::default() };
    check.walk(&json, &mut Vec::new());
    let canonical = check.issues.is_empty().then(|| json.sorted().to_string().into_bytes());
    let canonical = canonical.map(|bytes| (sha256(&bytes), bytes)).map(|(hash, bytes)| (bytes, hex(&hash)));
    let pack = match &json {
        Json::Map(_) if canonical.as_ref().is_some_and(|(bytes, _)| bytes.len() > MOST) => check.none("too_large", ""),
        Json::Map(top) => check.pack(top, &json),
        _ if check.issues.is_empty() => check.none("not_object", ""),
        _ => None,
    };
    let pack = pack.filter(|_| check.issues.is_empty());
    let issues = pack.as_ref().map_or(check.issues, looked_at_twice);
    Checked { pack, issues, more: check.more, canonical }
}

/// How deep the brackets of a file nest, told by its bytes before anything is made of them.
fn deepest(bytes: &[u8]) -> usize {
    let (mut deep, mut deepest, mut quoted) = (0_usize, 0, false);
    let mut bytes = bytes.iter();
    while let Some(byte) = bytes.next() {
        match byte {
            b'\\' if quoted => _ = bytes.next(),
            b'"' => quoted = !quoted,
            b'[' | b'{' if !quoted => {
                deep += 1;
                deepest = deepest.max(deep);
            }
            b']' | b'}' if !quoted => deep = deep.saturating_sub(1),
            _ => {}
        }
    }
    deepest
}

/// What a text must keep to.
#[derive(Clone, Copy)]
pub(super) struct Words {
    pub least: usize,
    pub most: usize,
    /// Whether it may have more than one line.
    pub lines: bool,
    /// Whether it is shown as it is written, with no brace in it.
    pub as_is: bool,
    /// Whether a tag's words may be put into it.
    pub holes: bool,
}

pub(super) const fn upto(most: usize) -> Words {
    Words { least: 1, most, lines: false, as_is: false, holes: false }
}

/// One reading of one file.
#[derive(Default)]
pub(super) struct Check<'a> {
    asked: Asked<'a>,
    pub issues: Vec<Issue>,
    more: usize,
    pub settings: Vec<Setting>,
    pub links: Vec<String>,
}

/// A place in a file, on the way to it.
enum Step<'a> {
    Name(&'a str),
    Place(usize),
}

pub(super) fn at(path: &str, key: &str) -> String {
    if path.is_empty() { key.into() } else { format!("{path}.{key}") }
}

/// A text as it was written, with a letter that no pack may have for half a one.
pub(super) fn said(it: &Json) -> Option<String> {
    let whole = |half: Result<char, _>| half.unwrap_or('\u{e000}');
    match it {
        Json::Text(it) => Some(it.clone()),
        Json::Halves(it) => Some(char::decode_utf16(it.iter().copied()).map(whole).collect()),
        _ => None,
    }
}

impl Check<'_> {
    pub fn error(&mut self, code: &'static str, path: impl Into<String>) {
        if self.issues.len() < TOLD {
            self.issues.push(Issue { code, path: path.into() });
        } else {
            self.more += 1;
        }
    }
    fn none<T>(&mut self, code: &'static str, path: &str) -> Option<T> {
        self.error(code, path);
        None
    }
    fn or_fault(&mut self, does: Option<Does>, code: &'static str, path: &str) -> Option<Does> {
        if does.is_none() { self.none(code, path) } else { does }
    }
    /// The same of something that is not what it should be. Of a fraction that was said already.
    pub fn wrong(&mut self, it: &Json, code: &'static str, path: impl Into<String>) {
        if !matches!(it, Json::Real(_)) {
            self.error(code, path);
        }
    }

    /// Finds what no pack can have anywhere: fractions, which not everyone writes the same, and names with half a letter.
    fn walk<'a>(&mut self, it: &'a Json, to: &mut Vec<Step<'a>>) {
        let path = |to: &[Step]| {
            to.iter().fold(String::new(), |path, step| match step {
                Step::Name(name) => at(&path, name),
                Step::Place(place) => format!("{path}[{place}]"),
            })
        };
        let inside: Vec<_> = match it {
            Json::List(all) => all.iter().enumerate().map(|(place, one)| (Step::Place(place), one)).collect(),
            Json::Map(all) => all.0.iter().map(|(name, one)| (Step::Name(name), one)).collect(),
            Json::Real(_) => return self.error("fraction", path(to)),
            _ => return,
        };
        for (step, one) in inside {
            let is_half = matches!(step, Step::Name(name) if name.contains('\u{fffd}'));
            to.push(step);
            if is_half {
                self.error("bad_text", path(to));
            }
            self.walk(one, to);
            to.pop();
        }
    }

    pub fn object<'a>(&mut self, it: &'a Json, path: &str) -> Option<&'a Map> {
        if it.map().is_none() {
            self.wrong(it, "not_object", path);
        }
        it.map()
    }
    /// Every name in a map that isn't one of `names` is a fault: whoever reads a pack is to see all that it does.
    pub fn known(&mut self, map: &Map, path: &str, names: &[&str]) {
        for (name, _) in map.0.iter().filter(|(name, _)| !names.contains(&name.as_str())) {
            self.error("unknown_field", at(path, name));
        }
    }

    pub fn string(&mut self, map: &Map, key: &str, path: &str, needed: bool) -> Option<String> {
        let Some(it) = map.get(key) else {
            return if needed { self.none("missing", &at(path, key)) } else { None };
        };
        let text = said(it);
        if text.is_none() {
            self.wrong(it, "wrong_type", at(path, key));
        }
        text
    }
    pub fn text(&mut self, map: &Map, key: &str, path: &str, needed: bool, words: Words) -> Option<String> {
        let text = self.string(map, key, path, needed)?;
        self.words(&text, &at(path, key), words);
        Some(text)
    }
    pub fn words(&mut self, text: &str, path: &str, words: Words) {
        let long = units::length(text);
        let has_brace = text.contains(['{', '}']);
        let bad_template = if words.as_is { has_brace } else { !words.holes && text.contains("{tag:") };
        let faults = [
            (!is_plain(text, words.lines), "bad_text"),
            (long < words.least, "too_short"),
            (long > words.most, "too_long"),
            (bad_template, "bad_template"),
        ];
        faults.into_iter().filter(|(is_so, _)| *is_so).for_each(|(_, code)| self.error(code, path));
    }
    pub fn boolean(&mut self, map: &Map, key: &str, path: &str, needed: bool) -> Option<bool> {
        match map.get(key) {
            None if needed => self.none("missing", &at(path, key)),
            Some(it) if it.bool().is_none() => {
                self.wrong(it, "wrong_type", at(path, key));
                None
            }
            it => it?.bool(),
        }
    }
    /// A list, of which no more is looked at than there may be.
    pub fn list<'a>(&mut self, map: &'a Map, key: &str, path: &str, needed: bool, (least, most): (usize, usize)) -> Option<&'a [Json]> {
        let path = at(path, key);
        let Some(it) = map.get(key) else {
            return if needed { self.none("missing", &path) } else { None };
        };
        let Some(all) = it.list() else {
            self.wrong(it, "wrong_type", path);
            return None;
        };
        if all.len() < least {
            self.error("too_few", &path);
        }
        if all.len() > most {
            self.error("too_many", &path);
        }
        Some(&all[..all.len().min(most)])
    }
    /// The texts of a list. What is none, and what is there twice, is a fault.
    pub fn strings(&mut self, all: &[Json], path: &str, once: bool) -> Vec<String> {
        let (mut texts, mut seen) = (Vec::new(), HashSet::new());
        for (i, it) in all.iter().enumerate() {
            let Some(text) = said(it) else {
                self.wrong(it, "wrong_type", format!("{path}[{i}]"));
                continue;
            };
            if once && !seen.insert(text.clone()) {
                self.error("duplicate", format!("{path}[{i}]"));
            }
            texts.push(text);
        }
        texts
    }
    /// The texts of a list at the top, each of which `is` one that can be there, or a fault of that `code`.
    fn each(&mut self, top: &Map, key: &str, needed: bool, many: (usize, usize), code: &'static str, is: impl Fn(&str) -> bool) -> Vec<String> {
        let all = self.list(top, key, "", needed, many).unwrap_or_default();
        let texts = self.strings(all, key, true);
        for (i, _) in texts.iter().enumerate().filter(|(_, text)| !is(text)) {
            self.error(code, format!("{key}[{i}]"));
        }
        texts
    }
    pub fn icon(&mut self, name: &str, path: &str) {
        if !is_icon(name) {
            self.error("bad_icon_name", path);
        }
    }
    /// A name that people see must not read as one of the app's own.
    pub fn name(&mut self, name: &str, path: &str) {
        if is_plain(name, false) && is_apps_name(name) {
            self.error("name_reserved", path);
        }
    }

    fn pack(&mut self, top: &Map, json: &Json) -> Option<Pack> {
        #[rustfmt::skip]
        const FIELDS: [&str; 20] = [
            "format", "id", "version", "name", "tagline", "description", "icon", "symbol", "hue", "shelf", "labels",
            "permissions", "links", "shots", "developer", "support", "whatsNew", "minApp", "settings", "rules",
        ];
        let format = top.get("format").and_then(Json::str).unwrap_or_default();
        let rules = top.get("rules").and_then(Json::map);
        let names = |name| rules.is_some_and(|rules| rules.get(name).is_some());
        if !(matches!(format, FORMAT | TEXTS | EFFECTS | CORE) || format == FORM && names("form")) {
            return self.none("format_unknown", "format");
        }
        let (asks_for_all, is_core) = (format == FORMAT, format == CORE);
        let is_effects = format == EFFECTS && !names("spaces");
        self.known(top, "", &FIELDS);
        let to_send = self.asked.to_send;
        let id = self.string(top, "id", "", true);
        if let Some(id) = &id {
            match id.as_str() {
                id if !is_id(id) => self.error("bad_id", "id"),
                id if is_apps_id(id) => self.error("id_reserved", "id"),
                id if to_send && is_example(id) => self.error("id_example", "id"),
                _ => {}
            }
        }
        let own_version = self.string(top, "version", "", true);
        if own_version.as_deref().is_some_and(|text| version(text).is_none()) {
            self.error("bad_version", "version");
        }
        let name = self.text(top, "name", "", true, upto(32));
        name.iter().for_each(|name| self.name(name, "name"));
        let tagline = self.text(top, "tagline", "", true, upto(60));
        let description = self.text(top, "description", "", true, Words { lines: true, ..upto(1500) });
        let icon = self.string(top, "icon", "", to_send).and_then(|icon| self.picture(&icon));
        let symbol = self.string(top, "symbol", "", false);
        symbol.iter().for_each(|symbol| self.icon(symbol, "symbol"));
        let hue = self.string(top, "hue", "", true);
        if hue.as_deref().is_some_and(|hue| !HUES.contains(&hue)) {
            self.error("bad_hue", "hue");
        }
        if self.string(top, "shelf", "", true).is_some_and(|shelf| !SHELVES.contains(&shelf.as_str())) {
            self.error("bad_shelf", "shelf");
        }
        self.each(top, "labels", true, (1, 4), "bad_label", |label| LABELS.contains(&label));

        if is_core {
            if !parts::is_core(top) {
                self.error("bad_core", "rules.core");
            }
        } else if id.as_deref().is_some_and(parts::is_feature) {
            self.error("id_reserved", "id");
        }
        let known: Vec<_> = PERMISSIONS.into_iter().filter(|name| asks_for_all || !name.contains('.')).collect();
        let mut listed = Vec::new();
        if !is_effects && !is_core {
            listed = self.each(top, "permissions", true, (0, known.len()), "bad_permission", |name| known.contains(&name));
        }
        let permissions: Vec<_> = known.into_iter().filter(|name| listed.iter().any(|one| one == name)).collect();

        let links = self.list(top, "links", "", false, (0, 1)).unwrap_or_default();
        self.links = self.strings(links, "links", true);
        for (i, link) in self.links.clone().iter().enumerate().filter(|(_, link)| !is_plain(link, false) || !is_address(link)) {
            self.error(if is_plain(link, false) { "bad_url" } else { "bad_text" }, format!("links[{i}]"));
        }
        self.each(top, "shots", false, (0, 4), "bad_shot", |shot| is_hex(shot, 64));
        let developer = self.string(top, "developer", "", to_send);
        if developer.as_deref().is_some_and(|name| !is_developer(name)) {
            self.error("bad_developer", "developer");
        }
        if let Some(Err(code)) = self.string(top, "support", "", to_send).map(|address| support(&address)) {
            self.error(code, "support");
        }
        self.text(top, "whatsNew", "", false, Words { least: 0, lines: true, ..upto(500) });
        let min_app = self.string(top, "minApp", "", false).map(|text| version(&text));
        match min_app {
            Some(None) => self.error("bad_version", "minApp"),
            Some(Some(needs)) if app_version(self.asked.app).is_some_and(|app| needs > app) => self.error("needs_newer_app", "minApp"),
            _ => {}
        }
        let settings = self.list(top, "settings", "", false, (0, 24)).unwrap_or_default();
        self.read_settings(settings);

        let Some(it) = top.get("rules") else { return self.none("missing", "rules") };
        let rules = self.object(it, "rules")?;
        let has_more = top.get("settings").is_some() || top.get("links").is_some();
        let part = match &rules.0[..] {
            _ if is_core => "core",
            _ if is_effects => "effects",
            [(name, _)] if asks_for_all && ["messages", "form", "tool", "spaces", "mcp"].contains(&name.as_str()) => name,
            _ if asks_for_all => return self.none("bad_module", "rules"),
            _ if format == EFFECTS => "spaces",
            _ if format == FORM => "form",
            _ => "messages",
        };
        let does = match part {
            "core" => Some(Does::Core),
            "effects" => self.or_fault(Effects::read(top).map(Does::Effects), "bad_effect", "rules.effects"),
            "spaces" => self.or_fault(parts::spaces(top).map(Does::Spaces), "bad_spaces", "rules.spaces"),
            "form" => self.or_fault(Form::read(top).map(Does::Form), "bad_form", "rules.form"),
            "mcp" => {
                let pictures = id.as_deref().and_then(|id| Pictures::read(id, &rules.0[0].1)).filter(|_| !has_more);
                let does = self.or_fault(pictures.map(Box::new).map(Does::Pictures), "bad_mcp", "rules.mcp");
                if listed != ["mcp.images"] {
                    self.error("bad_permission", "permissions");
                }
                if min_app.is_none_or(|needs| needs.is_some_and(|needs| needs < PICTURES_SINCE)) {
                    self.error("bad_mcp", "minApp");
                }
                does
            }
            "tool" => {
                if has_more {
                    self.error("bad_tool", "rules.tool");
                }
                let tool = Tool::read(&rules.0[0].1);
                match &tool {
                    Some(tool) => self.asks_for(&uses(tool), &listed),
                    None => self.error("bad_tool", "rules.tool"),
                }
                tool.map(Box::new).map(Does::Tool)
            }
            _ => {
                let (rules, path) = if asks_for_all { (self.object(&rules.0[0].1, "rules.messages")?, "rules.messages") } else { (rules, "rules") };
                let rules = Rules::read(self, rules, path, asks_for_all);
                self.asks_for(&rules.uses(asks_for_all), &listed);
                Some(Does::Texts(rules))
            }
        };
        Some(Pack {
            id: id?,
            version: own_version?,
            name: name?,
            tagline: tagline?,
            description: description?,
            symbol: symbol.unwrap_or_else(|| "puzzle".into()),
            hue: hue?,
            icon,
            developer,
            links: std::mem::take(&mut self.links),
            permissions,
            settings: std::mem::take(&mut self.settings),
            does: does?,
            json: json.clone(),
        })
    }

    /// The picture of a pack: a square one, as base64.
    fn picture(&mut self, text: &str) -> Option<Vec<u8>> {
        let is_right =
            |bytes: &Vec<u8>| bytes.len() <= 36_000 && matches!(png::size(bytes), Some((wide, high)) if wide == high && (64..=512).contains(&wide));
        let picture = Some(text).filter(|text| text.len() <= 48_000).and_then(bytes_of).filter(is_right);
        if picture.is_none() { self.none("bad_icon", "icon") } else { picture }
    }

    fn read_settings(&mut self, all: &[Json]) {
        for (i, it) in all.iter().enumerate() {
            let path = format!("settings[{i}]");
            if let Some(it) = self.object(it, &path) {
                self.setting(it, &path);
            }
        }
    }
    fn setting(&mut self, it: &Map, path: &str) -> Option<()> {
        let kind = self.string(it, "type", path, true)?;
        let fields: &[&str] = match kind.as_str() {
            "toggle" => &["type", "label", "hint", "icon", "key", "default"],
            "choice" => &["type", "label", "hint", "icon", "key", "default", "options"],
            "words" => &["type", "label", "hint", "icon", "key", "placeholder"],
            "note" => &["type", "label", "hint", "icon"],
            "heading" => &["type", "label", "hint"],
            _ => return self.none("wrong_type", &at(path, "type")),
        };
        self.known(it, path, fields);
        let key = if fields.contains(&"key") { self.string(it, "key", path, true) } else { None };
        if let Some(key) = &key {
            if !is_key(key, 24) {
                self.error("bad_key", at(path, "key"));
            } else if self.kind_of(key).is_some() {
                self.error("duplicate", at(path, "key"));
            }
        }
        let label = self.text(it, "label", path, true, upto(60)).unwrap_or_default();
        self.text(it, "hint", path, false, Words { lines: true, ..upto(200) });
        if fields.contains(&"icon")
            && let Some(icon) = self.string(it, "icon", path, false)
        {
            self.icon(&icon, &at(path, "icon"));
        }
        let kind = match kind.as_str() {
            "toggle" => Kind::Toggle(self.boolean(it, "default", path, true).unwrap_or(false)),
            "choice" => {
                let options = self.list(it, "options", path, true, (2, 8));
                let values = self.options(options.unwrap_or_default(), &at(path, "options"));
                let chosen = self.string(it, "default", path, true);
                if options.is_some() && chosen.as_ref().is_some_and(|chosen| !is_value(chosen) || !values.contains(chosen)) {
                    self.error("choice_default", at(path, "default"));
                }
                Kind::Choice(values, chosen.unwrap_or_default())
            }
            "words" => {
                self.text(it, "placeholder", path, false, upto(60));
                Kind::Words
            }
            _ => Kind::Note,
        };
        self.settings.push(Setting { key, label, kind });
        Some(())
    }
    /// The values of a choice.
    fn options(&mut self, all: &[Json], path: &str) -> Vec<String> {
        let mut values = Vec::new();
        for (i, it) in all.iter().enumerate() {
            let path = format!("{path}[{i}]");
            let Some(it) = self.object(it, &path) else { continue };
            self.known(it, &path, &["value", "label", "hint"]);
            if let Some(value) = self.string(it, "value", &path, true) {
                if !is_value(&value) {
                    self.error("bad_key", at(&path, "value"));
                } else if values.contains(&value) {
                    self.error("duplicate", at(&path, "value"));
                }
                values.push(value);
            }
            self.text(it, "label", &path, true, upto(40));
            self.text(it, "hint", &path, false, upto(120));
        }
        values
    }
    /// What the setting of that key is.
    pub fn kind_of(&self, key: &str) -> Option<&Kind> {
        self.settings.iter().find(|one| one.key.as_deref() == Some(key)).map(|one| &one.kind)
    }

    /// What a pack uses it must ask for, and it may ask for nothing else.
    fn asks_for(&mut self, uses: &[&str], listed: &[String]) {
        for _ in uses.iter().filter(|name| !listed.iter().any(|one| one == *name)) {
            self.error("needs_permission", "permissions");
        }
        for (i, _) in listed.iter().enumerate().filter(|(_, name)| PERMISSIONS.contains(&name.as_str()) && !uses.contains(&name.as_str())) {
            self.error("permission_unused", format!("permissions[{i}]"));
        }
    }
}

/// Whether it can be what a choice is kept as.
fn is_value(text: &str) -> bool {
    (1..=16).contains(&text.len()) && text.bytes().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
}

fn uses(tool: &Tool) -> Vec<&'static str> {
    let is_so = [
        ("ui.tool", true),
        ("call.sounds", !tool.pads.is_empty()),
        ("call.music", tool.music.is_some()),
        ("call.dj", tool.music == Some(true)),
        ("copy", tool.buttons.iter().any(|button| button.does == parts::Press::Copy)),
    ];
    is_so.into_iter().filter(|(_, is_so)| *is_so).map(|(name, _)| name).collect()
}

/// Words that are in nearly every text.
const COMMON: [&str; 30] = [
    "the", "you", "your", "and", "for", "are", "our", "this", "that", "with", "have", "will", "from", "now", "get", "new", "can", "any", "all",
    "one", "out", "day", "see", "use", "hi", "hello", "thanks", "ok", "yes", "no",
];

/// What whoever made a pack, and whoever reviews it, should look at once more.
fn looked_at_twice(pack: &Pack) -> Vec<Issue> {
    let mut all = Vec::new();
    let none = Rules::default();
    let rules = pack.rules().unwrap_or(&none);
    let start = if pack.asks_for_all() { "rules.messages" } else { "rules" };
    let mut warn = |code, path: String| all.push(Issue { code, path });
    for (i, rule) in rules.tags.iter().enumerate() {
        for (key, phrases) in [("any", rule.any.as_deref().unwrap_or_default()), ("all", &rule.all)] {
            for (j, phrase) in phrases.iter().enumerate().filter(|(_, phrase)| !phrase.has_token()) {
                if let [only] = runs(&phrase.source).collect::<Vec<_>>()[..]
                    && (units::length(only) <= 4 || COMMON.contains(&only.to_lowercase().as_str()))
                {
                    warn("broad_phrase", format!("{start}.tags[{i}].{key}[{j}]"));
                }
            }
        }
    }
    let description = pack.description.to_lowercase();
    if ["http://", "https://", "www."].iter().any(|start| description.contains(start)) {
        warn("description_link", "description".into());
    }
    let used = rules.tags_used();
    let mut told = HashSet::new();
    for (i, rule) in rules.tags.iter().enumerate() {
        if !used.contains(rule.tag.as_str()) && told.insert(&rule.tag) {
            warn("unused_tag", format!("{start}.tags[{i}].tag"));
        }
    }
    if rules.actions.iter().any(|action| action.is_link()) {
        warn("opens_links", "links[0]".into());
    }
    all
}
