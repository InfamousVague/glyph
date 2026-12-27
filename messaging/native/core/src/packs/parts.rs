//! The parts a pack may have in place of rules for texts: a form that writes one, a small tool, what a workspace shows, a
//! service that makes pictures, effects as one types, and the app's own features. Each is read whole, or not at all.
use super::names::{host, is_address, is_key};
use super::png;
use super::program::{Kind, Program, Value};
use super::words::{is_line, is_plain};
use crate::json::{Json, Map};
use crate::text::{base64, units};
use std::collections::HashSet;

/// The formats a pack may be in: the one of today, and those before it, in which each part had one of its own.
pub const FORMAT: &str = "uplink-plugin/1";
pub const TEXTS: &str = "ghost-plugin/1";
pub const FORM: &str = "ghost-plugin/2";
/// Two parts are in this one, told apart by the name the rules give them.
pub const EFFECTS: &str = "ghost-plugin/3";
pub const CORE: &str = "ghost-plugin/4";

/// Whether a map has no names but these.
fn only(map: &Map, names: &[&str]) -> bool {
    map.0.iter().all(|(name, _)| names.contains(&name.as_str()))
}
fn has_any(map: &Map, names: &[&str]) -> bool {
    names.iter().any(|name| map.get(name).is_some())
}
/// Whether it is a list of one thing, that text.
fn is_single(it: Option<&Json>, text: &str) -> bool {
    matches!(it.and_then(Json::list), Some([one]) if one.str() == Some(text))
}
/// A list of one to `most`.
fn some_of(it: Option<&Json>, most: usize) -> Option<&[Json]> {
    it?.list().filter(|all| (1..=most).contains(&all.len()))
}
/// The one thing of `pack` that its rules have, under `name`.
fn rule<'a>(pack: &'a Map, name: &str) -> Option<&'a Json> {
    pack.get("rules")?.map().filter(|rules| rules.0.len() == 1)?.get(name)
}
/// Bytes as base64 writes them, and in no other way.
pub fn bytes_of(text: &str) -> Option<Vec<u8>> {
    base64::decode(text).filter(|bytes| base64::encode(bytes) == text)
}

#[derive(Clone, Debug, PartialEq)]
pub enum Asks {
    Text,
    Number,
    OneOf(Vec<String>),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Field {
    pub id: String,
    pub label: String,
    pub asks: Asks,
    pub required: bool,
}

/// What is asked before a text is written, and the text with a place for each answer.
#[derive(Clone, Debug, PartialEq)]
pub struct Form {
    pub fields: Vec<Field>,
    template: String,
}

/// Why a form's text can't be written.
#[derive(Clone, Debug, PartialEq)]
pub enum Unwritten {
    /// The answer to the field of this place is none, or not of the kind it asks for.
    Answer(usize),
    /// It would be empty, or too long.
    Whole,
}

impl Form {
    pub fn read(pack: &Map) -> Option<Self> {
        let form = rule(pack, "form")?.map().filter(|form| form.0.len() == 2)?;
        let template = form.get("template")?.text()?.into_owned();
        let fields = some_of(form.get("fields"), 8)?.iter().map(Field::read).collect::<Option<Vec<_>>>()?;
        let ids: HashSet<_> = fields.iter().map(|field| field.id.as_str()).collect();
        let (parts, used) = holes(&template);
        let each_once = ids.len() == fields.len() && used.len() == ids.len() && used.into_iter().collect::<HashSet<_>>() == ids;
        let is_form = is_line(&template.replace('\n', " "), 600)
            && each_once
            && !parts.iter().any(|part| part.contains(['{', '}']))
            && is_single(pack.get("permissions"), "write")
            && !has_any(pack, &["settings", "links"]);
        is_form.then_some(Self { fields, template })
    }

    /// The text for these `answers`, by the ids of the fields: words as they are, that mention nobody and are no command.
    pub fn write<'a>(&self, answers: impl Fn(&str) -> &'a str) -> Result<String, Unwritten> {
        if let Some(at) = self.fields.iter().position(|field| !field.takes(answers(&field.id))) {
            return Err(Unwritten::Answer(at));
        }
        let (parts, used) = holes(&self.template);
        let answers = used.into_iter().map(|id| units::trim(answers(id))).chain([""]);
        let text: String = parts.into_iter().zip(answers).flat_map(|(part, answer)| [part, answer]).collect();
        let text = units::trim(&text);
        if !(1..=1800).contains(&units::length(text)) {
            return Err(Unwritten::Whole);
        }
        let mut last = '\n';
        Ok(text.chars().map(|c| as_is(std::mem::replace(&mut last, c), c)).collect())
    }
}

/// A letter that says no more than it is: a wide one in the place of one that marks something up.
fn as_is(before: char, c: char) -> char {
    match c {
        '@' => '＠',
        '<' => '‹',
        '>' => '›',
        '*' => '＊',
        '_' => '＿',
        '`' => 'ˋ',
        '~' => '～',
        '|' => '｜',
        '/' if matches!(before, '\n' | '\r' | '\u{2028}' | '\u{2029}') => '／',
        _ => c,
    }
}

fn is_field(id: &str) -> bool {
    let rest = |c: u8| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'_';
    (1..=24).contains(&id.len()) && id.as_bytes()[0].is_ascii_lowercase() && id.bytes().all(rest)
}

/// The words of a template, and the ids of the fields whose answers go between them.
fn holes(template: &str) -> (Vec<&str>, Vec<&str>) {
    let (mut parts, mut ids, mut from, mut at) = (Vec::new(), Vec::new(), 0, 0);
    while let Some(open) = template[at..].find('{').map(|open| at + open) {
        at = open + 1;
        if let Some((id, _)) = template[at..].split_once('}').filter(|(id, _)| is_field(id)) {
            parts.push(&template[from..open]);
            ids.push(id);
            at += id.len() + 1;
            from = at;
        }
    }
    parts.push(&template[from..]);
    (parts, ids)
}

impl Field {
    fn read(it: &Json) -> Option<Self> {
        let field = it.map().filter(|field| only(field, &["id", "label", "kind", "required", "choices"]))?;
        let id = field.get("id")?.str().filter(|id| is_field(id))?;
        let label = field.get("label")?.text().filter(|label| is_line(label, 40))?;
        let asks = match (field.get("kind")?.str()?, field.get("choices")) {
            ("text", None) => Asks::Text,
            ("number", None) => Asks::Number,
            ("choice", choices) => {
                let choices = some_of(choices, 12).filter(|all| all.len() > 1)?;
                let choice = |it: &Json| it.text().filter(|it| is_line(it, 48)).map(|it| it.into_owned());
                let choices = choices.iter().map(choice).collect::<Option<Vec<_>>>()?;
                (choices.iter().collect::<HashSet<_>>().len() == choices.len()).then_some(Asks::OneOf(choices))?
            }
            _ => return None,
        };
        let required = field.get("required").map_or(Some(true), Json::bool)?;
        Some(Self { id: id.into(), label: label.into_owned(), asks, required })
    }
    /// Whether it is an answer, as it was typed.
    pub fn takes(&self, answer: &str) -> bool {
        let answer = units::trim(answer);
        if answer.is_empty() {
            return !self.required;
        }
        is_line(answer, 240)
            && match &self.asks {
                Asks::Text => true,
                Asks::Number => answer.len() <= 16 && answer.bytes().all(|c| c.is_ascii_digit()),
                Asks::OneOf(choices) => choices.iter().any(|choice| choice == answer),
            }
    }
}

/// Where a tool may be opened from.
const SLOTS: [&str; 6] = ["list.header", "conversation.composer", "workspace.menu", "workspace.chat.header", "call.controls", "space.header"];
/// What a tool with a player may read of what is playing.
const MUSIC: [(&str, Kind); 5] = [
    ("music.title", Kind::Text),
    ("music.artist", Kind::Text),
    ("music.playing", Kind::Flag),
    ("music.waiting", Kind::Number),
    ("music.live", Kind::Flag),
];

/// What pressing a button does with what its program comes to.
#[derive(Clone, Debug, PartialEq)]
pub enum Press {
    Copy,
    /// Asks for a song.
    Queue,
    /// Keeps it under that name.
    Keep(String),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Button {
    pub label: String,
    pub does: Press,
    pub program: Program,
}

/// What a pad plays: a sound of the app's, or one in the pack, eight bits each at 16,000 a second.
#[derive(Clone, Debug, PartialEq)]
pub enum Sound {
    Stock(String),
    Own(Vec<u8>),
}

/// A small page: fields to type in, values it keeps while it is open, lines worked out of both, and buttons.
#[derive(Clone, Debug, PartialEq)]
pub struct Tool {
    pub slots: Vec<String>,
    /// The label of each field, by its name.
    pub inputs: Vec<(String, String)>,
    pub first: Vec<(String, Value)>,
    pub lines: Vec<(String, Program)>,
    pub buttons: Vec<Button>,
    pub pads: Vec<(String, Sound)>,
    /// Whether it has a player, and whether that offers to play to everyone.
    pub music: Option<bool>,
}

impl Tool {
    /// Whether it does something in a call, for which each call agrees to it.
    pub fn is_calls(&self) -> bool {
        !self.pads.is_empty() || self.music.is_some()
    }
    pub fn read(it: &Json) -> Option<Self> {
        let tool = it.map().filter(|tool| only(tool, &["slots", "inputs", "state", "lines", "buttons", "pads", "music"]))?;
        let pads = tool.get("pads").map_or(Some(Vec::new()), pads)?;
        let music = tool.get("music").map(player).map_or(Some(None), |it| it.map(Some))?;
        let in_call = !pads.is_empty() || music.is_some();
        // In the order of their names, so that a pack that was signed lays them out as the one that was tried.
        let named = |name: &str| {
            let mut all = match tool.get(name) {
                None => Vec::new(),
                Some(it) => it.map().filter(|all| all.0.len() <= 6)?.0.iter().collect(),
            };
            all.sort_by(|a, b| units::order(&a.0, &b.0));
            Some(all)
        };
        let slots = some_of(tool.get("slots"), SLOTS.len())?.iter().map(Json::str).collect::<Option<Vec<_>>>()?;
        let is_once = slots.iter().collect::<HashSet<_>>().len() == slots.len();
        let is_calls = slots.contains(&"call.controls") && slots.iter().all(|slot| matches!(*slot, "call.controls" | "space.header"));
        let inputs: Vec<_> = named("inputs")?.into_iter().map(|(name, it)| Some((name.clone(), label(it.str()?)?))).collect::<Option<_>>()?;
        let first: Vec<_> = named("state")?.into_iter().map(|(name, it)| Some((name.clone(), Value::read(it)?))).collect::<Option<_>>()?;
        let mut names: HashSet<_> = inputs.iter().map(|(name, _)| name).collect();
        let is_named =
            names.iter().all(|name| is_key(name, 24)) && first.iter().all(|(name, _)| is_key(name, 24) && name != "copy" && names.insert(name));
        let of = |name: &str| {
            let music = MUSIC.iter().find(|(own, _)| *own == name && music.is_some()).map(|(_, kind)| *kind);
            let text = inputs.iter().any(|(own, _)| own == name).then_some(Kind::Text);
            music.or(text).or_else(|| Some(first.iter().find(|(own, _)| own == name)?.1.kind()))
        };
        let lines = named("lines")?;
        let is_whole =
            slots.iter().all(|slot| SLOTS.contains(slot)) && is_once && (is_calls || !in_call) && is_named && (in_call || !lines.is_empty());
        let lines = lines.into_iter().map(|(name, code)| Some((label(name)?, Program::read(code, of)?))).collect::<Option<_>>()?;
        let button = |(name, it): &(String, Json)| {
            let [(does, code)] = &it.map()?.0[..] else { return None };
            let program = Program::read(code, of)?;
            let (does, takes) = match does.as_str() {
                "copy" => (Press::Copy, Kind::Text),
                "music.add" => (Press::Queue, music.map(|_| Kind::Text)?),
                name => (Press::Keep(name.into()), first.iter().find(|(own, _)| own == name)?.1.kind()),
            };
            (program.gives == takes).then_some(Button { label: label(name)?, does, program })
        };
        let buttons = named("buttons")?.into_iter().map(button).collect::<Option<_>>()?;
        let slots = slots.into_iter().map(Into::into).collect();
        is_whole.then_some(Self { slots, inputs, lines, buttons, pads, music, first })
    }
}

fn label(text: &str) -> Option<String> {
    (!text.is_empty() && units::length(text) <= 40 && is_plain(text, false)).then(|| text.into())
}

/// Whether a player offers to play to everyone; none for what is no player.
fn player(it: &Json) -> Option<bool> {
    let it = it.map().filter(|it| only(it, &["provider", "host"]) && it.get("provider").and_then(Json::str) == Some("spotify"))?;
    it.get("host").map_or(Some(false), Json::bool)
}

const SOUNDS: [&str; 12] = ["airhorn", "applause", "tada", "rimshot", "drumroll", "trombone", "crickets", "ding", "buzzer", "boing", "pew", "whoosh"];
/// How much sound a pack may have: ten seconds.
const SAMPLES: usize = 160_000;

fn pads(it: &Json) -> Option<Vec<(String, Sound)>> {
    let (mut names, mut total) = (HashSet::new(), 0);
    let pad = |it: &Json| {
        let pad = it.map().filter(|pad| pad.0.len() == 2)?;
        let name = pad.get("label")?.str().filter(|name| units::length(name) <= 32).and_then(label)?;
        let sound = match pad.get("stock").and_then(Json::str).filter(|name| SOUNDS.contains(name)) {
            Some(stock) => Sound::Stock(stock.into()),
            None => {
                let sound = pad.get("pcm")?.str().filter(|text| text.len() <= 4 * SAMPLES.div_ceil(3)).and_then(bytes_of)?;
                total += sound.len();
                (!sound.is_empty() && total <= SAMPLES).then_some(Sound::Own(sound))?
            }
        };
        names.insert(name.clone()).then_some((name, sound))
    };
    some_of(Some(it), 16)?.iter().map(pad).collect()
}

/// What a workspace is to show.
pub fn spaces(pack: &Map) -> Option<Vec<String>> {
    let is_module = pack.get("format").and_then(Json::str) == Some(FORMAT);
    let is_empty = |name| pack.get(name).map(|it| it.list().is_some_and(<[_]>::is_empty));
    let mut shown = rule(pack, "spaces")?;
    if is_module {
        shown = shown.map().filter(|it| it.0.len() == 1)?.get("features")?;
    }
    let is_allowed = match is_module {
        true => is_single(pack.get("permissions"), "ui.spaces") && !has_any(pack, &["settings", "links"]),
        false => is_empty("permissions") == Some(true) && is_empty("links") != Some(false) && is_empty("settings") != Some(false),
    };
    let shown: Vec<_> = some_of(Some(shown), 5)?.iter().map(Json::str).collect::<Option<_>>()?;
    let is_known = shown.iter().all(|one| ["channels", "pins", "notes", "tasks", "quiet"].contains(one));
    let is_once = shown.iter().collect::<HashSet<_>>().len() == shown.len();
    (is_allowed && is_known && is_once && shown.contains(&"channels")).then(|| shown.into_iter().map(Into::into).collect())
}

/// The app's own features that a pack only switches on: by id, with the name it must have and the version they came in.
const FEATURES: [(&str, &str, &str); 3] = [("vault", "Vault", "0.14.5"), ("drop", "Drop", "0.14.6"), ("sharelocation", "Share Location", "0.14.6")];

pub fn is_feature(id: &str) -> bool {
    FEATURES.iter().any(|(own, ..)| *own == id)
}
/// Whether a pack is one of those, and says nothing else.
pub fn is_core(pack: &Map) -> bool {
    let text = |name| pack.get(name).and_then(Json::str);
    FEATURES.iter().any(|(id, name, version)| {
        (text("id"), text("name"), text("minApp")) == (Some(*id), Some(*name), Some(*version))
            && rule(pack, "core").and_then(Json::str) == Some(id)
            && is_single(pack.get("permissions"), &format!("core.{id}"))
            && !has_any(pack, &["links", "settings"])
    })
}

/// A service that makes pictures, as anyone may know of it: where it is, which of its tools make one and tell how far it
/// is, and by which public names one signs in.
#[derive(Clone, Debug, PartialEq)]
pub struct Pictures {
    pub endpoint: String,
    pub domain: String,
    pub tool: String,
    pub status_tools: Vec<String>,
    pub issuer: Option<String>,
    pub codex_client: Option<String>,
    pub client_id: Option<String>,
    pub cover: Option<Vec<u8>>,
}

/// The version of the app that first had it.
pub const PICTURES_SINCE: [u32; 3] = [0, 15, 19];

impl Pictures {
    pub fn read(id: &str, it: &Json) -> Option<Self> {
        const NAMES: [&str; 9] = ["provider", "endpoint", "domain", "tool", "statusTools", "issuer", "codexClient", "clientId", "cover"];
        let it = it.map().filter(|it| only(it, &NAMES) && it.get("provider").and_then(Json::str) == Some(id))?;
        let domain = it.get("domain")?.str().filter(|domain| host(domain) == *domain && is_address(&format!("https://{domain}")))?;
        let address = |it: &Json| {
            let address = it.str().filter(|it| is_address(it))?;
            let mut parts = address["https://".len()..].split('/');
            let host = parts.next()?;
            let is_part = |part: &str| {
                let plain = |c: u8| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'.' | b'~' | b'-');
                !matches!(part, "" | "." | "..") && part.bytes().all(plain)
            };
            let is_there = host.strip_suffix(domain).is_some_and(|before| before.is_empty() || before.ends_with('.'));
            (is_there && parts.all(is_part)).then(|| address.to_owned())
        };
        let client = |name| match it.get(name) {
            None => Some(None),
            Some(it) => {
                let plain = |c: u8| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'.' | b'-');
                let is_one = |it: &&str| (1..=128).contains(&it.len()) && !it.starts_with('.') && it.bytes().all(plain);
                it.str().filter(is_one).map(|it| Some(it.to_owned()))
            }
        };
        let (codex_client, client_id) = (client("codexClient")?, client("clientId")?);
        let issuer = match it.get("issuer") {
            None => None,
            Some(it) => Some(address(it)?),
        };
        let status_tools = it.get("statusTools").map_or(Some(&[][..]), Json::list)?;
        let status_tools = status_tools.iter().map(Json::str).collect::<Option<Vec<_>>>()?;
        let is_status = status_tools.iter().all(|tool| matches!(*tool, "get_task" | "get_task_status"))
            && status_tools.len() <= status_tools.iter().collect::<HashSet<_>>().len();
        let is_tool = |tool: &&str| ["generate_image", "create_image", "text_to_image", "image_generate"].contains(tool);
        let cover = match it.get("cover") {
            None => None,
            Some(it) => Some(it.str().filter(|it| it.len() <= 200_000).and_then(bytes_of).filter(|bytes| png::is_within(bytes, 64..=1600))?),
        };
        (is_status && issuer.is_some() == (codex_client.is_some() || client_id.is_some())).then_some(Self {
            endpoint: address(it.get("endpoint")?)?,
            domain: domain.into(),
            tool: it.get("tool")?.str().filter(is_tool)?.into(),
            status_tools: status_tools.into_iter().map(Into::into).collect(),
            issuer,
            codex_client,
            client_id,
            cover,
        })
    }
}

/// What is seen as one types.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Seen {
    Particles { count: i64, gravity: i64 },
    Shake { across: i64, down: i64 },
}

/// An effect, with the settings of the pack's that switch it, say how strong it is and in which colours.
#[derive(Clone, Debug, PartialEq)]
pub struct Effect {
    pub seen: Seen,
    /// How long it lasts, in milliseconds.
    pub lasts: i64,
    pub enabled_by: Option<String>,
    pub strength: Option<String>,
    pub colours: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Effects {
    /// Whether it may know the app's colour.
    pub knows_colour: bool,
    pub all: Vec<Effect>,
}

impl Effects {
    /// Whether whoever agreed to `old` has agreed to this one too.
    pub fn is_within(&self, old: Option<&Self>) -> bool {
        let of = |it: &Self, particles: bool| it.all.iter().any(|one| matches!(one.seen, Seen::Particles { .. }) == particles);
        old.is_some_and(|old| {
            (old.knows_colour || !self.knows_colour) && [true, false].iter().all(|of_kind| !of(self, *of_kind) || of(old, *of_kind))
        })
    }

    pub fn read(pack: &Map) -> Option<Self> {
        let (mut asked, mut operations) = (HashSet::new(), HashSet::new());
        for it in some_of(pack.get("permissions"), 3)? {
            let it = it.map().filter(|it| only(it, &["permission", "scope"]))?;
            let name = it.get("permission")?.str()?;
            let scope = |names: &[&str]| it.get("scope")?.map().filter(|scope| only(scope, names));
            let is_right = match name {
                "perm.composer.typing" => it.get("scope").is_none(),
                "perm.theme.read" => is_single(scope(&["tokens"])?.get("tokens"), "accent"),
                "perm.renderer.write" => {
                    let scope = scope(&["surfaces", "operations"])?;
                    let known =
                        |it: &Json| it.str().filter(|it| matches!(*it, "particles" | "shake")).is_some_and(|it| operations.insert(it.to_owned()));
                    is_single(scope.get("surfaces"), "window.content") && some_of(scope.get("operations"), 2)?.iter().all(known)
                }
                _ => false,
            };
            if !is_right || !asked.insert(name) {
                return None;
            }
        }
        let settings = pack.get("settings").map_or(Some(&[][..]), |it| some_of(Some(it), 12))?;
        let is_setting = |it: &Json| matches!(it.get_str("type"), Some("toggle" | "choice"));
        let keys: HashSet<_> = settings.iter().filter_map(|it| it.get("key")?.text()).collect();
        let is_asked = ["perm.composer.typing", "perm.renderer.write"].iter().all(|name| asked.contains(name));
        if !settings.iter().all(is_setting) || keys.len() < settings.len() || !is_asked || has_any(pack, &["links"]) {
            return None;
        }
        let all: Vec<_> = some_of(rule(pack, "effects"), 2)?.iter().map(|it| Effect::read(it, settings, &mut operations)).collect::<Option<_>>()?;
        let knows_colour = asked.contains("perm.theme.read");
        (operations.is_empty() && knows_colour == all.iter().any(|one| one.colours.is_some())).then_some(Self { knows_colour, all })
    }
}

impl Effect {
    /// One of a pack with these `settings`, which must be of an operation that is left to it.
    fn read(it: &Json, settings: &[Json], left: &mut HashSet<String>) -> Option<Self> {
        let it = it.map()?;
        let text = |name: &str| it.get(name).and_then(Json::str);
        let particles = text("operation")? == "particles";
        let own: &[&str] = if particles { &["origin", "count", "gravity", "palette"] } else { &["amplitudeX", "amplitudeY"] };
        let is_known = |name: &str| ["on", "operation", "surface", "enabledBy", "intensity", "durationMs"].contains(&name) || own.contains(&name);
        let is_placed = text("on") == Some("composer.typed")
            && text("surface") == Some("window.content")
            && (!particles || text("origin") == Some("composer.caret"));
        if !it.0.iter().all(|(name, _)| is_known(name)) || !is_placed || !left.remove(text("operation")?) {
            return None;
        }
        // The setting that says it, which has just these values where it is one of several.
        let by = |name: &str, values: &[&str]| -> Option<Option<String>> {
            let Some(key) = it.get(name) else { return Some(None) };
            let key = key.str()?;
            let setting = settings.iter().find(|one| one.get_str("key") == Some(key))?;
            let is_one = |it: &Json| it.get_str("value").is_some_and(|value| values.contains(&value));
            let is_right = match values {
                [] => setting.get_str("type") == Some("toggle"),
                _ => {
                    setting.get_str("type") == Some("choice")
                        && setting.get("options")?.list().filter(|all| all.len() == values.len())?.iter().all(is_one)
                }
            };
            is_right.then(|| Some(key.into()))
        };
        let number = |name: &str, from: i64, to: i64| it.get(name)?.int().filter(|it| (from..=to).contains(it));
        Some(Self {
            seen: match particles {
                true => Seen::Particles { count: number("count", 1, 12)?, gravity: number("gravity", 0, 1200)? },
                false => Seen::Shake { across: number("amplitudeX", 0, 3)?, down: number("amplitudeY", 0, 3)? },
            },
            lasts: if particles { number("durationMs", 100, 800)? } else { number("durationMs", 60, 150)? },
            enabled_by: by("enabledBy", &[])?,
            strength: by("intensity", &["subtle", "normal", "extreme"])?,
            colours: by("palette", &["rainbow", "accent"])?,
        })
    }
}
