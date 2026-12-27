//! A pack's tool while it is open: what was typed in it, what it keeps, and what its lines and buttons make of both. All of
//! it is gone when it is closed.
use super::parts::{Press, Tool};
use super::program::Value;
use crate::text::units;

/// The most that is typed in a field, and that a button copies.
const TYPED: usize = 200;

pub struct Open<'a> {
    tool: &'a Tool,
    values: Vec<(String, Value)>,
}

/// What is playing, for a tool with a player.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Playing {
    pub title: String,
    pub artist: String,
    pub is_playing: bool,
    pub waiting: i64,
    pub is_live: bool,
}

/// What a button came to.
#[derive(Clone, Debug, PartialEq)]
pub enum Pressed {
    Kept,
    /// The app shows it beside the button, whatever the pack called that.
    Copy(String),
    /// A link to a song that is asked for.
    Queue(String),
}

impl<'a> Open<'a> {
    pub fn new(tool: &'a Tool) -> Self {
        let mut values = tool.first.clone();
        values.extend(tool.inputs.iter().map(|(name, _)| (name.clone(), Value::Text(String::new()))));
        let mut open = Self { tool, values };
        open.hear(Playing::default());
        open
    }

    pub fn hear(&mut self, playing: Playing) {
        if self.tool.music.is_some() {
            self.set("music.title", Value::Text(playing.title));
            self.set("music.artist", Value::Text(playing.artist));
            self.set("music.playing", Value::Flag(playing.is_playing));
            self.set("music.waiting", Value::Number(playing.waiting));
            self.set("music.live", Value::Flag(playing.is_live));
        }
    }

    pub fn edit(&mut self, field: &str, text: &str) {
        if self.tool.inputs.iter().any(|(name, _)| name == field) {
            self.set(field, Value::Text(text.chars().take(TYPED).collect()));
        }
    }

    /// Restores the page's values in the types declared by the tool. Playback always comes from the host.
    pub(super) fn restore(&mut self, kept: impl IntoIterator<Item = (String, String)>) {
        for (name, text) in kept {
            let Some((_, value)) = self.values.iter_mut().find(|(key, _)| *key == name) else { continue };
            *value = match value {
                Value::Number(_) => Value::Number(text.parse().unwrap_or_default()),
                Value::Flag(_) => Value::Flag(text == "true"),
                Value::Text(_) => Value::Text(text),
            }
            .held();
        }
    }
    pub(super) fn kept(&self) -> impl Iterator<Item = (String, String)> + '_ {
        self.values.iter().filter(|(key, _)| !key.starts_with("music.")).map(|(key, value)| (key.clone(), value.said()))
    }

    /// What each button displays. Never run a change of state to draw a page.
    pub(super) fn previews(&mut self) -> Vec<String> {
        (0..self.tool.buttons.len())
            .map(|index| {
                if matches!(self.tool.buttons[index].does, Press::Keep(_)) {
                    return String::new();
                }
                match self.press(index) {
                    Some(Pressed::Copy(text) | Pressed::Queue(text)) => text,
                    _ => String::new(),
                }
            })
            .collect()
    }

    fn set(&mut self, name: &str, value: Value) {
        self.values.retain(|(own, _)| own != name);
        self.values.push((name.into(), value));
    }
    fn value(&self, name: &str) -> Option<Value> {
        self.values.iter().find(|(own, _)| own == name).map(|(_, value)| value.clone())
    }

    /// Its lines, each with its label.
    pub fn lines(&self) -> Vec<(&str, String)> {
        let of = |name: &str| self.value(name);
        self.tool.lines.iter().filter_map(|(label, program)| Some((label.as_str(), program.run(of)?.said()))).collect()
    }

    /// None where there is no such button. What a button would copy may be asked for at any time: it changes nothing.
    pub fn press(&mut self, button: usize) -> Option<Pressed> {
        let button = self.tool.buttons.get(button)?;
        let value = button.program.run(|name| self.value(name))?;
        Some(match &button.does {
            Press::Copy => Pressed::Copy(units::cut(&value.said(), TYPED).into()),
            Press::Queue => Pressed::Queue(units::trim(&value.said()).into()),
            Press::Keep(name) => {
                let name = name.clone();
                self.set(&name, value);
                Pressed::Kept
            }
        })
    }
}
