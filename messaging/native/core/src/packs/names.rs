//! What things of a pack may be called: ids and keys, versions, the names the app keeps for its own, and the addresses a
//! pack may send someone to.
use super::words::{folded, has_own_word, is_plain};
use crate::text::{is_gap, units};

/// Ids that are the app's own plugins', their sections' and the app's words.
#[rustfmt::skip]
const APPS_IDS: [&str; 39] = [
    "github", "notion", "spotify", "codes", "kinds", "spam", "embeds", "actions", "replies", "quiet", "strangers", "cleaner", "translate",
    "recordcall", "scribe", "captions", "watch", "debt", "political", "sales", "scams", "reminders", "food", "deliveries", "appointments",
    "notices", "other", "ghost", "ghostmessaging", "official", "admin", "system", "market", "marketplace", "store", "plugin", "plugins",
    "settings", "messages",
];
/// The ids of the examples in the handbook, which nobody is to take by sending one in as it is.
const EXAMPLES: [&str; 2] = ["bills", "parcels"];
/// What the app's own plugins and their sections read as, once folded.
#[rustfmt::skip]
const APPS_NAMES: [&str; 49] = [
    "appointments", "autoleveler", "claude", "cleaner", "codes", "codex", "debtcollectors", "deliveriestracking", "discord",
    "discordcloner", "fooddelivery", "gameactivity", "github", "googlechat", "humancheck", "instagram", "kindsoftext", "likelyscams",
    "linkpreviews", "livecaptions", "matrix", "messenger", "microsoftteams", "musicactivity", "notificationsreceipts", "notion",
    "paymentreminders", "performance", "political", "quickactions", "quiethours", "recordcall", "replies", "salessolicitors", "scribe",
    "signal", "slack", "soundboard", "spam", "spamfilter", "spotify", "telegram", "translate", "unknownnumbers", "voicechanger", "wallet",
    "watchtogether", "whatsapp", "x",
];
/// No developer's name has one of these in it.
const DEVELOPERS: [&str; 6] = ["uplink", "ghost", "gogho", "official", "verified", "support"];

pub const HUES: [&str; 16] = [
    "amber", "blue", "coral", "cyan", "green", "indigo", "lime", "magenta", "mint", "orange", "purple", "red", "rose", "slate", "yellow", "graphite",
];
#[rustfmt::skip]
pub const LABELS: [&str; 16] = [
    "bills", "codes", "deliveries", "events", "filters", "health", "language", "money", "quiet", "replies", "safety", "school", "shopping",
    "sorting", "travel", "work",
];
pub const SHELVES: [&str; 4] = ["organise", "safety", "messages", "tools"];

/// The pictures a pack may name for its buttons and sections.
#[rustfmt::skip]
const ICONS: [&str; 261] = [
    "activity", "alarm-clock", "alert-circle", "alert-triangle", "align-left", "anchor", "archive", "archive-restore", "arrow-down",
    "arrow-down-to-line", "arrow-left", "arrow-right", "arrow-up", "arrow-up-right-from-square", "arrow-up-to-line", "asterisk", "at-sign",
    "audio-lines", "ban", "baseline", "bell", "bold", "book", "book-open", "book-open-text", "bookmark", "bookmark-check", "bot",
    "box-select", "braces", "brain", "brush-cleaning", "calculator", "calendar-days", "calendar-plus", "calendar-search", "calendar-x",
    "chart-gantt", "chart-no-axes-combined", "check", "check-check", "check-circle-2", "check-square", "chevron-down", "chevron-left",
    "chevron-right", "chevron-up", "chevrons-down", "chevrons-down-up", "chevrons-up", "chevrons-up-down", "circle", "circle-alert",
    "circle-check", "circle-dashed", "circle-dot", "circle-help", "circle-minus", "circle-question-mark", "circle-stop", "circle-user",
    "circle-x", "clipboard-paste", "clock", "code", "code-square", "compass", "contact-2", "contact-round", "copy", "copy-plus", "crown",
    "curly-braces", "database", "door-open", "download", "ear", "edit", "edit-3", "ellipsis", "ellipsis-vertical", "equal", "eraser",
    "external-link", "eye", "eye-off", "feather", "file", "file-code", "file-plus", "file-text", "film", "flag", "flame", "flask-conical",
    "folder", "folder-input", "folder-open", "folder-plus", "gauge", "ghost", "git-branch", "globe", "graduation-cap", "grid-2-x-2-plus",
    "grid-2x2-plus", "grip-vertical", "group", "hard-drive", "hard-drive-download", "hard-drive-upload", "hash", "heading", "heading-1",
    "heading-2", "heading-3", "help-circle", "highlighter", "history", "hourglass", "image", "image-plus", "info", "italic",
    "kanban-square", "key-round", "laptop", "layout-grid", "layout-list", "lightbulb", "link", "link-2", "list", "list-checks",
    "list-filter", "list-ordered", "list-plus", "list-todo", "list-tree", "loader-2", "loader-circle", "locate-fixed", "lock", "log-out",
    "magnet", "mail", "map-pin", "map-pinned", "maximize", "megaphone", "menu", "message-circle-question", "message-circle-question-mark",
    "message-square", "message-square-dashed", "message-square-plus", "message-square-quote", "mic", "minus", "minus-circle",
    "more-horizontal", "more-vertical", "network", "palette", "panel-left", "pause", "pen-box", "pen-line", "pen-square", "pencil",
    "pencil-line", "phone", "pin", "pin-off", "play", "plus", "puzzle", "refresh-cw", "repeat", "replace", "rotate-ccw", "rotate-ccw-clock",
    "rotate-cw", "scan-text", "scissors", "scroll-text", "search", "send", "settings", "shapes", "share-2", "shield-check", "sidebar",
    "sigma", "sliders-horizontal", "smartphone", "snowflake", "sparkles", "spell-check", "spline", "square", "square-arrow-out-up-right",
    "square-check-big", "square-code", "square-dashed", "square-dashed-text", "square-kanban", "square-pen", "square-radical", "stars",
    "sticker", "stop-circle", "store", "strikethrough", "subscript", "sun", "sun-moon", "sunrise", "superscript", "swatch-book", "table",
    "tag", "terminal", "text", "text-align-start", "text-cursor-input", "text-quote", "text-search", "text-select", "text-selection",
    "ticket", "trash", "trash-2", "triangle-alert", "type", "underline", "undo-2", "unlink", "usb", "user-2", "user-check", "user-circle",
    "user-group", "user-minus", "user-plus", "user-round", "user-x", "users", "video", "volume-2", "wand-2", "wand-sparkles", "waves",
    "waves-horizontal", "wifi", "wifi-off", "workflow", "x", "x-circle", "zoom-in", "zoom-out",
];
/// Of those, the app's own mark and those that say something of it.
const APPS_ICONS: [&str; 3] = ["ghost", "store", "shield-check"];

pub fn is_icon(name: &str) -> bool {
    ICONS.binary_search(&name).is_ok() && !APPS_ICONS.contains(&name)
}

/// Whether it is a key: small letters and digits, a letter first, at most `most` of them.
pub fn is_key(text: &str, most: usize) -> bool {
    let plain = |c: u8| c.is_ascii_lowercase() || c.is_ascii_digit();
    (1..=most).contains(&text.len()) && text.as_bytes()[0].is_ascii_lowercase() && text.bytes().all(plain)
}
pub fn is_id(text: &str) -> bool {
    text.len() >= 3 && is_key(text, 24)
}
/// Whether an id is one of the app's own, or reads as one.
pub fn is_apps_id(id: &str) -> bool {
    APPS_IDS.contains(&id) || has_own_word(id)
}
pub fn is_example(id: &str) -> bool {
    EXAMPLES.contains(&id)
}
/// Whether a name reads as one of the app's own.
pub fn is_apps_name(name: &str) -> bool {
    let folded = folded(name);
    APPS_NAMES.contains(&folded.as_str()) || has_own_word(&folded)
}
pub fn is_developer(name: &str) -> bool {
    let plain = |c: u8| c.is_ascii_lowercase() || c.is_ascii_digit();
    let is_name = (3..=20).contains(&name.len()) && plain(name.as_bytes()[0]) && name.bytes().all(|c| plain(c) || matches!(c, b'.' | b'_'));
    is_name && !name.contains("..") && !DEVELOPERS.iter().any(|own| name.contains(own))
}

/// The id the app's list of plugins has a pack under: none of its own begins with x.
pub fn listed(id: &str) -> String {
    format!("x{id}")
}
/// The id of the pack listed so; none for a plugin that is no pack.
pub fn pack_of(listed: &str) -> Option<&str> {
    listed.strip_prefix('x').filter(|id| is_id(id) && !is_apps_id(id))
}
/// A pack's section as the list knows it. A section's key has no digits, so the last 0 is where it begins.
pub fn section_of(id: &str, key: &str) -> String {
    format!("x{id}0{key}")
}
/// A pack's tag, which is no other pack's and none of the app's.
pub fn tag_of(id: &str, tag: &str) -> String {
    format!("x{id}.{tag}")
}

/// A version: three numbers of up to five digits, which are compared one after another. None for what is none.
pub fn version(text: &str) -> Option<[u32; 3]> {
    let number = |text: &str| {
        let is_one = (1..=5).contains(&text.len()) && text.bytes().all(|c| c.is_ascii_digit()) && (text == "0" || !text.starts_with('0'));
        is_one.then(|| text.parse().ok())?
    };
    let mut parts = text.split('.').map(number);
    let three = [parts.next()??, parts.next()??, parts.next()??];
    parts.next().is_none().then_some(three)
}
/// The version of an app, whatever is said after it (0.16.6+412).
pub fn app_version(text: &str) -> Option<[u32; 3]> {
    let (first, rest) = text.split_once('.')?;
    let (second, rest) = rest.split_once('.')?;
    let third = rest.bytes().take_while(u8::is_ascii_digit).count().min(5);
    let third = if rest.starts_with('0') { 1 } else { third };
    version(&format!("{first}.{second}.{}", &rest[..third]))
}

/// The longest an address may be.
const ADDRESS: usize = 200;
/// Names that only a home knows.
const LOCAL: [&str; 6] = [".local", ".lan", ".home", ".internal", ".localhost", ".arpa"];
/// The app opens some addresses of its own itself, so no button may lead to one.
const APPS_HOSTS: [&str; 3] = ["satellite.im", "gogho.st", "ghost-sms.com"];

/// Whether a pack may lead to it: https, a name that everyone has the same for, and nothing hidden before or after it.
pub fn is_address(address: &str) -> bool {
    let is_hidden = |c| is_gap(c) || matches!(c, '{' | '}' | '#');
    let Some(rest) = address.strip_prefix("https://").filter(|_| units::length(address) <= ADDRESS) else { return false };
    !address.contains(is_hidden) && is_host(host(rest))
}
/// The name in an address, without what leads up to it.
pub fn host(rest: &str) -> &str {
    &rest[..rest.find(['/', '?']).unwrap_or(rest.len())]
}
pub fn is_email(address: &str) -> bool {
    let Some((name, host)) = address.split_once('@') else { return false };
    let in_name = |c: u8| c.is_ascii_alphanumeric() || matches!(c, b'.' | b'_' | b'%' | b'+' | b'-');
    let labels = host.split('.').count();
    address.len() <= ADDRESS && (1..=64).contains(&name.len()) && name.bytes().all(in_name) && labels <= 5 && is_host(&host.to_ascii_lowercase())
}

/// Two names or more with dots between them. The last is letters alone: a browser reads a host that ends in a number as
/// an address on somebody's own network.
fn is_host(host: &str) -> bool {
    let is_label = |label: &str| {
        let plain = |c: u8| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-';
        (1..=63).contains(&label.len()) && label.bytes().all(plain) && !label.starts_with('-') && !label.ends_with('-') && !label.starts_with("xn--")
    };
    let is_last = |label: &str| label.len() >= 2 && label.bytes().all(|c| c.is_ascii_lowercase());
    let is_apps = |own: &&str| host.strip_suffix(*own).is_some_and(|before| before.is_empty() || before.ends_with('.'));
    let Some((_, last)) = host.rsplit_once('.') else { return false };
    host.split('.').all(is_label) && is_last(last) && !LOCAL.iter().any(|end| host.ends_with(end)) && !APPS_HOSTS.iter().any(is_apps)
}

pub(super) fn email_like(address: &str) -> bool {
    address.contains('@') && !address.contains("://")
}

/// Whether it can be what a pack says for help: an email address or an address, with the code of what it is not.
pub fn support(address: &str) -> Result<(), &'static str> {
    match email_like(address) {
        _ if !is_plain(address, false) => Err("bad_text"),
        true => is_email(address).then_some(()).ok_or("bad_email"),
        false => is_address(address).then_some(()).ok_or("bad_url"),
    }
}
