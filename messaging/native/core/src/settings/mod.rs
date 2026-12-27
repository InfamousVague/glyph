//! The choices made on this device. The host keeps the old form alongside the
//! database while earlier versions and the phone's notification service read it.
mod choices;
pub mod controls;
pub mod export;
pub mod inspection;
pub mod pages;
pub mod record;
pub mod standalone;
#[cfg(test)]
mod tests;

use self::choices::{ChoiceRule, SettingsDisplay, SettingsLookChange};
use crate::running::{Core, Engine, Kept};
use crate::{calls, wire};
use std::collections::BTreeMap;

#[cfg(not(target_family = "wasm"))]
pub const TABLES: &str = "CREATE TABLE settings(name TEXT PRIMARY KEY, value TEXT NOT NULL) WITHOUT ROWID;";

wire! {
    /// None removes a choice. An empty value is a choice in its own right.
    pub struct ChoiceUpdate {
        pub name: String,
        pub value: Option<String>,
    }
    pub struct SharedPackChoice {
        pub name: String,
        pub choice: String,
        pub values: Vec<String>,
    }
    pub struct ChoiceEffect {
        pub plugins: bool,
        pub filters: bool,
    }
}

calls! {
    now {
        /// The settings of a device. Load once, for the screens that read them without waiting.
        pub fn settings_catalog(computer: bool, store: bool) -> Vec<ChoiceRule> {
            choices::catalog(computer,store)
        }

        /// Whether a value belongs to the named shared part and is one this device understands.
        pub fn settings_accepts(part: &str, name: &str, value: &str) -> bool {
            choices::accepts(part,name,value)
        }

        /// Whether a switch is on. A caller can give a fallback for an unmade choice.
        pub fn settings_flag(name: &str, value: Option<&str>, fallback: Option<bool>, computer: bool, store: bool) -> bool {
            if store && name == "dev_mode" { return false; }
            if let Some(value) = value { return value == "on"; }
            if let Some(on) = fallback { return on; }
            match name {
                "enter_sends" => computer,
                "net_lan" => false,
                _ => choices::find(name).is_none_or(|rule| rule.fallback != "off"),
            }
        }

        /// What a choice changed on screen also invalidates.
        pub fn settings_effect(name: &str) -> ChoiceEffect {
            let plugin = name.starts_with("plugin");
            ChoiceEffect { plugins: plugin || name == "dev_mode", filters: plugin || name.starts_with("filter_") }
        }

        /// The slider's nearest step between its ends.
        pub fn settings_text_step(percent: f64) -> i32 {
            choices::step(percent)
        }

        /// What to draw after the device's brightness or one of these choices changes.
        pub fn settings_display(theme: &str, dark: bool, chosen: &str, bubble: &str, scale: &str, size: &str) -> SettingsDisplay {
            choices::display(theme,dark,chosen,bubble,scale,size)
        }

        /// The writes for one choice of look, in order. Empty next settles a retired look on opening.
        pub fn settings_look(current: &str, next: &str, prefs: Vec<Kept>, custom: bool) -> Vec<SettingsLookChange> {
            choices::look_changes(current,next,&prefs,custom)
        }

        /// An old switch only counts until the person chooses a noise mode.
        pub fn settings_noise(mode: &str, old: &str, computer: bool) -> String {
            match mode {
                "rnnoise" | "deepfilter" | "off" | "webrtc" => mode,
                _ if old == "on" => "webrtc",
                _ if computer => "deepfilter",
                _ => "rnnoise",
            }.into()
        }
    }
    turn {
        /// Begins after the conversations have opened the database. A supplied copy wins, including
        /// deletions made by another version. Without one the database supplies the last choices.
        pub fn settings_begin(core: &mut Core, prefs: Option<Vec<Kept>>) {
            *core.settings = Settings::default();
            #[cfg(not(target_family = "wasm"))]
            if let Some(db) = &core.database {
                core.settings.values = db.find("SELECT name, value FROM settings", [], |row| Ok((row.get(0)?,row.get(1)?))).into_iter().collect();
            }
            if let Some(prefs) = prefs {
                let current: BTreeMap<_,_> = prefs.into_iter().map(|one| (one.name,one.value)).collect();
                let old: Vec<_> = core.settings.values.keys().filter(|name| !current.contains_key(*name)).cloned().collect();
                for name in old { change(core, name, None); }
                for (name,value) in current { change(core,name,Some(value)); }
                commit(core);
            }
            core.settings.reset = true;
        }

        /// A batch of changes, in the order chosen. Unchanged choices do not wake a screen.
        pub fn settings_change(core: &mut Core, changes: Vec<ChoiceUpdate>) {
            for change_in in changes { change(core,change_in.name,change_in.value); }
            commit(core);
        }
    }
    watch {
        /// Settings of reviewed packs that may be shared across devices.
        pub fn settings_packs(core: &Core, account: &str) -> Vec<SharedPackChoice> {
            crate::packs::portable::settings(account,&core.packs.installed).into_iter()
                .map(|s| SharedPackChoice {name:s.name, choice:s.choice, values:s.values}).collect()
        }
    }
    feed {
        /// A complete copy to begin with, then just the changes made in a turn.
        pub fn settings_changes(core: &Core, first: bool) -> Option<ChoiceBatch> {
            let settings = &*core.settings;
            if first || settings.reset {
                let changes = settings.values.iter().map(|(name,v)| ChoiceUpdate {name:name.clone(), value:Some(v.clone())}).collect();
                Some(ChoiceBatch { reset:true, changes })
            } else {
                (!settings.news.is_empty()).then(|| ChoiceBatch { reset:false, changes:settings.news.clone() })
            }
        }
    }
}

wire! {
    pub struct ChoiceBatch {
        pub reset: bool,
        pub changes: Vec<ChoiceUpdate>,
    }
}

#[derive(Default)]
pub struct Settings {
    values: BTreeMap<String, String>,
    reset: bool,
    news: Vec<ChoiceUpdate>,
}

impl Engine for Settings {
    fn settle(&mut self) {
        self.news.clear();
        self.reset = false;
    }
}

fn change(core: &mut Core, name: String, value: Option<String>) {
    if core.settings.values.get(&name) == value.as_ref() {
        return;
    }
    if let Some(v) = &value {
        #[cfg(not(target_family = "wasm"))]
        if let Some(db) = &core.database {
            db.change("INSERT OR REPLACE INTO settings(name, value) VALUES (?1, ?2)", [&name, v]);
        }
        core.settings.values.insert(name.clone(), v.clone());
    } else {
        #[cfg(not(target_family = "wasm"))]
        if let Some(db) = &core.database {
            db.change("DELETE FROM settings WHERE name = ?1", [&name]);
        }
        core.settings.values.remove(&name);
    }
    core.settings.news.push(ChoiceUpdate { name, value });
}

fn commit(_core: &Core) {
    #[cfg(not(target_family = "wasm"))]
    if let Some(db) = &_core.database {
        db.commit();
    }
}
