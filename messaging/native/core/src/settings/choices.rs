//! One description of each choice. The last column is the part of the account's
//! record that carries it. A default is for reading and never seeds that record.
use crate::json::Json;
use crate::look::{self, LOOKS};
use crate::packs::portable::Topic;
use crate::running::Kept;
use crate::text::units;
use crate::wire;
use std::sync::LazyLock;

wire! {
    pub struct ChoiceRule {
        pub name: String,
        pub fallback: String,
        pub values: Vec<String>,
        pub page: String,
        pub needs: String,
        pub shared: String,
        pub prefix: bool,
    }
    /// A change of look may remember a pack without drawing anything.
    pub struct SettingsLookChange {
        pub name: String,
        pub value: String,
        pub draw: bool,
    }
    pub struct SettingsDisplay {
        pub default_look: String,
        pub look: String,
        pub bubble: String,
        pub percent: i32,
    }
}

const LANGUAGES: &[&str] = &[
    "en", "ar", "bn", "de", "el", "es", "fa", "fr", "he", "hi", "id", "it", "ja", "ko", "mr", "nl", "pl", "pt", "ru", "sw", "ta", "te", "th", "tr",
    "uk", "ur", "vi", "zh",
];
const SOUNDS: &[&str] = &[
    "incoming-call",
    "outgoing-call",
    "mute",
    "unmute",
    "deafen",
    "undeafen",
    "user-joined",
    "connected",
    "disconnected",
    "user-moved",
    "ptt-on",
    "ptt-off",
    "stream-started",
    "stream-ended",
    "new-message",
    "error",
    "notification",
];
const FLAG: &[&str] = &["on", "off"];

pub static RULES: LazyLock<Vec<ChoiceRule>> = LazyLock::new(|| {
    let mut rules = Vec::new();
    let mut add = |name: &str, fallback: &str, values: &[&str], page: &str, needs: &str, shared: &str| {
        let prefix = name.ends_with('*');
        rules.push(ChoiceRule {
            name: name.trim_end_matches('*').into(),
            fallback: fallback.into(),
            values: values.iter().copied().map(Into::into).collect(),
            page: page.into(),
            needs: needs.into(),
            shared: shared.into(),
            prefix,
        });
    };
    add("look", "", LOOKS, "appearance", "", "look");
    add("theme", "dark", &["system", "light", "dark"], "appearance", "", "look");
    for name in ["bubble", "theme_bubble", "bubble_before_look"] {
        add(name, if name == "bubble_before_look" { "white" } else { "" }, &[], "appearance", "", "look");
    }
    for &name in LOOKS {
        if look::family(name) == name {
            add(&look::pack_key(name), "", &look::packs(name), "appearance", "", "look");
        }
    }
    add("custom_theme", "", &[], "manage-looks", "", "look");
    add("custom_css", "", &[], "manage-looks", "", "css");
    add("custom_css_on", "off", FLAG, "manage-looks", "", "css");
    add("custom_themes", "[]", &[], "manage-looks", "", "themes");
    add("text_size", "default", &["small", "default", "large", "larger"], "appearance", "", "");
    add("text_scale", "100", &[], "appearance", "", "");
    add("chat_bg", "none", &[], "background", "", "set");
    add("chat_bg_*", "", &[], "background", "", "");
    add("font", "default", &["default", "readable"], "appearance", "", "set");
    add("interface_motion", "subtle", &["off", "subtle", "playful"], "appearance", "", "set");
    for (name, page) in [
        ("effects", "effects"),
        ("big_emoji", "emoji-effects"),
        ("fold_reactions", "messages"),
        ("emoticons", "messages"),
        ("chat_picture_frames", "appearance"),
        ("delete_ask", "messages"),
        ("chat_map_summaries", "messages"),
        ("tldr_dashboard", "messages"),
    ] {
        add(name, "on", FLAG, page, "", "set");
    }
    add("emoji", "system", &["system", "noto", "twemoji", "openmoji", "outline"], "emoji", "", "set");
    add("emoji_tone", "0", &["0", "1", "2", "3", "4", "5"], "emoji", "", "set");
    add("sticker_pack", "", &[], "emoji", "", "set");
    add("work_look", "ledger", &["ledger", "card"], "work-apps", "", "set");
    for name in ["work_posts", "work_edits"] {
        add(name, "on", FLAG, "work-apps", "", "set");
    }
    add("work_skipped", "", &[], "work-apps", "", "set");
    add("language", "auto", &[&["auto"][..], LANGUAGES].concat(), "language", "", "set");
    add("summary_language", "original", &[&["original", "app"][..], LANGUAGES].concat(), "messages", "", "set");
    add("sound_motion", "bounce", &["center", "bounce", "orbit"], "sounds", "", "set");
    for sound in SOUNDS {
        add(&format!("sound_{sound}"), "on", FLAG, "sounds", "", "set");
    }
    for who in ["claude", "codex", "local"] {
        add(&format!("{who}_dm_pinned"), "1", &["0", "1"], "messages", "", "set");
        if who != "local" {
            for key in ["model", "effort"] {
                add(&format!("{who}_pick_{key}"), "", &[], "messages", "", "set");
            }
            add(&format!("{who}_dm_read"), "", &[], "messages", "", "assistant_read");
        }
    }
    add("keys", "{}", &[], "shortcuts", "", "keys");
    add("tldr_layout_v1*", "", &[], "messages", "", "front");
    add("tldr_dashboard:*", "off", FLAG, "messages", "", "front");
    add("tldr_hidden_v1:*", "", &[], "messages", "", "front");
    add("workspace_layout:*", "", &[], "connections", "", "channels");
    add("me_presence", "online", &["online", "away", "busy", "invisible"], "presence", "", "audience");
    add("me_listed", "off", FLAG, "presence", "", "audience");
    add("enter_sends", "off", FLAG, "messages", "", "");
    add("dev_nav_style", "rail", &["classic", "dock", "rail"], "developer", "dev_mode", "");
    add("api_port", "8765", &[], "api", "dev_mode", "");
    add("sound_quiet", "33", &[], "sounds", "sounds", "");
    for (page, needs, keys) in [
        ("notifications", "", "notif_preview notif_mentions notif_joins notif_island"),
        ("android-alerts", "android", "notif_code notif_bubbles gm_proxy"),
        ("keyboard", "android", "kbd_codes"),
        ("receipts", "texts", "delivery_reports read_reports"),
        ("messages", "", "summaries pace_summaries use_desktop_summaries"),
        ("encryption", "texts", "e2e_detect"),
        ("both-here", "", "both_here"),
        ("sounds", "", "sounds"),
        ("plugins", "", "plugins_sync_on"),
        ("routes-switches", "", "net_on title_relay_pill"),
        ("host-relay", "hosting", "relay_host_place relay_host_lan"),
        ("voice", "calls", "voice_echo voice_stereo"),
        ("usage", "analytics", "analytics_share"),
    ] {
        for name in keys.split_whitespace() {
            add(name, "on", FLAG, page, needs, "");
        }
    }
    for (page, needs, keys) in [
        ("messages", "computer", "send_phone_summaries"),
        ("messages", "", "local_ai_enabled"),
        ("voice", "calls", "push_to_talk voice_gain voice_music voice_duck_others voice_noise"),
        ("notifications", "", "stay_reachable"),
        ("developer", "", "dev_mode"),
        ("api", "dev_mode", "api_local api_lan api_remote"),
        ("agents", "", "agents_gateway"),
        ("routes-direct", "", "p2p_helpers_only"),
        ("host-relay", "hosting", "relay_host_on relay_host_quick"),
        ("usage", "store", "analytics_store_opt_in"),
        ("plugins", "", "settings_all_plugins"),
    ] {
        for name in keys.split_whitespace() {
            add(name, "off", FLAG, page, needs, "");
        }
    }
    // Empty means the device has never chosen, distinct from an explicit off.
    for (key, page) in [("net_direct", "routes-direct"), ("net_lan", "routes-lan"), ("fs_pq", "encryption-method")] {
        add(key, "", &["", "on", "off"], page, "", "");
    }
    add("bg_accept", "on", FLAG, "background", "", "");
    add("contacts_view", "directory", &["directory", "cards", "networks"], "contacts", "", "");
    add("files_sort", "newest", &["newest", "oldest", "name", "size", "type"], "files", "", "");
    add("files_view", "columns", &["columns", "grid", "activity"], "files", "", "");
    add("rcs_notice", "on", FLAG, "rcs", "", "");
    for name in ["rcs_setup", "rcs_on_chosen", "gm_silent_chosen"] {
        add(name, "off", FLAG, "rcs", "", "");
    }
    for name in ["onboarded", "history_done", "history_partial", "words_backed_up"] {
        add(name, "off", FLAG, "you", "", "");
    }
    add("secure_remind_at", "", &[], "you", "", "");
    add("desk_setup", "", &["", "due", "done"], "you", "computer", "");
    add("update_dismissed", "", &[], "updates", "", "");
    add("net_hops", "", &["", "2"], "ip-mask", "", "");
    add("relay_host_port", "7787", &[], "host-relay", "hosting", "");
    for name in ["net_hub", "net_off", "net_relays", "net_hub_auto", "net_circle_fallback", "p2p_helpers"] {
        add(name, "", &[], "routes-switches", "", "");
    }
    for key in ["input", "output", "camera", "input_name", "output_name", "camera_name"] {
        add(&format!("voice_{key}"), "", &[], "voice", "calls", "");
    }
    add("voice_kbps", "510", &["510", "256", "128", "64", "32"], "voice", "calls", "");
    add("voice_video", "1080", &["2160", "1080", "720", "480"], "voice", "calls", "");
    add("voice_noise_mode", "rnnoise", &["off", "webrtc", "rnnoise", "deepfilter"], "processing", "calls", "");
    add("spotify_lossless", "1", &["1", "0"], "voice", "spotify", "");
    add("soundboard_quiet", "", &["", "on"], "voice", "calls", "");
    add("call_float_large", "", &["", "1"], "voice", "calls", "");
    for (name, fallback) in [
        ("voice_in_volume", "100"),
        ("voice_out_volume", "100"),
        ("share_volume", "100"),
        ("spotify_volume", "60"),
        ("soundboard_volume", "70"),
        ("space_split_call", "0.66"),
        ("space_split_studio", "0.54"),
        ("spotify_headphones", ""),
        ("call_float_corner", ""),
        ("video_audio_language", ""),
        ("video_subtitle_language", ""),
    ] {
        add(name, fallback, &[], "voice", "calls", "");
    }
    for (topic, shared) in [(Topic::Preferences, "preferences"), (Topic::Filters, "filters")] {
        for name in topic.choices() {
            let values: &[&str] = match *name {
                "plugin_spam_level" => &["relaxed", "balanced", "strict", "strictest"],
                "plugin_translate_to" | "plugin_translate_known" => &[],
                _ => FLAG,
            };
            add(name, "", values, "plugins", "", shared);
        }
    }
    for (prefix, page) in [("plugin_*", "plugins"), ("humancheck_*", "connections"), ("filter_*", "plugins"), ("inbox_on_*", "connections")] {
        add(prefix, "", &[], page, "", "");
    }
    rules
});

pub fn catalog(computer: bool, store: bool) -> Vec<ChoiceRule> {
    let mut rules = RULES.clone();
    for rule in &mut rules {
        match rule.name.as_str() {
            "enter_sends" if computer => rule.fallback = "on".into(),
            "voice_noise_mode" if computer => rule.fallback = "deepfilter".into(),
            "dev_mode" if store => rule.values = vec!["off".into()],
            _ => (),
        }
    }
    rules
}

pub fn find(name: &str) -> Option<&'static ChoiceRule> {
    RULES.iter().find(|r| if r.prefix { name.starts_with(&r.name) } else { name == r.name })
}

/// Whether a value from another device can replace the one here. A custom theme
/// must also pass the theme reader. The other groups have readers of their own.
pub fn accepts(part: &str, name: &str, value: &str) -> bool {
    let Some(rule) = find(name).filter(|r| r.shared == part) else { return false };
    match part {
        "preferences" => return Topic::Preferences.takes(name, value),
        "filters" => return Topic::Filters.takes(name, value),
        "look" | "css" if value.is_empty() => return true,
        "look" | "css" | "set" | "keys" | "front" | "channels" => (),
        _ => return false,
    }
    match name {
        "bubble" | "theme_bubble" | "bubble_before_look" => units::length(value) <= 40,
        "custom_css" => units::length(value) <= 20_000,
        "sticker_pack" => units::length(value) <= 100,
        "work_skipped" => {
            value.is_empty() || value.split(',').all(|s| matches!(s, "notion" | "sentry" | "vercel" | "expo" | "linear" | "figma" | "github"))
        }
        "chat_bg" => background(value),
        "keys" => Json::read(value).is_some(),
        _ if name.ends_with("_pick_model") => units::length(value) <= 60,
        _ if name.ends_with("_pick_effort") => units::length(value) <= 20,
        _ if part == "channels" => value.is_empty() || Json::read(value).is_some(),
        _ if part == "front" && rule.values.is_empty() => Json::read(value).is_some(),
        _ => rule.values.iter().any(|v| v == value),
    }
}

fn background(value: &str) -> bool {
    // A private picture's path may be kept locally but must never travel as a preference.
    super::controls::background(value).is_some_and(|(kind, _)| kind != "image")
}

pub fn step(percent: f64) -> i32 {
    if !percent.is_finite() {
        return 100;
    }
    (percent.clamp(80., 150.) / 5.).round() as i32 * 5
}

pub fn percent(scale: &str, size: &str) -> i32 {
    let scale = units::trim(scale);
    let raw = match scale.strip_prefix("0x").or_else(|| scale.strip_prefix("0X")) {
        Some(n) => i64::from_str_radix(n, 16).ok().map(|v| v as f64),
        None => scale.parse::<f64>().ok().filter(|v| v.is_finite()),
    };
    step(raw.unwrap_or(match size {
        "small" => 90.,
        "large" => 115.,
        "larger" => 130.,
        _ => 100.,
    }))
}

pub fn display(theme: &str, dark: bool, chosen: &str, bubble: &str, scale: &str, size: &str) -> SettingsDisplay {
    let default_look = if theme == "dark" || theme == "system" && dark { "orbit" } else { "ghost" };
    let look = if chosen.is_empty() {
        default_look
    } else if LOOKS.contains(&chosen) {
        chosen
    } else {
        "ghost"
    };
    let bubble = if !bubble.is_empty() {
        bubble
    } else if look == "orbit" {
        "theme"
    } else {
        "white"
    };
    SettingsDisplay { default_look: default_look.into(), look: look.into(), bubble: bubble.into(), percent: percent(scale, size) }
}

pub fn look_changes(current: &str, next: &str, prefs: &[Kept], custom: bool) -> Vec<SettingsLookChange> {
    let value = |name: &str| prefs.iter().find(|k| k.name == name).map(|k| k.value.as_str());
    let settle = next.is_empty();
    let preset = LOOKS.contains(&next) && LOOKS.contains(&current);
    if !settle && !preset {
        return vec![];
    }
    look::changes(
        current,
        value("look").unwrap_or_default(),
        value("bubble").unwrap_or_default(),
        value("bubble_before_look").unwrap_or("white"),
        custom,
        if settle { "settle" } else { "preset" },
        next,
    )
    .into_iter()
    .map(|c| SettingsLookChange { name: c.key, value: c.value, draw: !c.quiet })
    .collect()
}
