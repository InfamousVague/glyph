//! Decisions for Settings rows. The phone supplies capabilities and readings;
//! views keep their translations, and forward presses to the selected action.
use crate::text::units;
use crate::{calls, names, wire};

names! {
    pub enum SettingsUpdateAction { None, Install, Check }
    pub enum SettingsUpdatePhase {
        Idle, Checking, Current, Available, Downloading, Permission, Ready, Installing,
        Offline, DifferentSignature, NotServing, Failed, Disabled
    }
    pub enum SettingsModelAction { Stop, Use, Retry, Resume, Download }
    pub enum SettingsModelPress { Summaries, Use, Download }
    pub enum SettingsModelDetail { Verifying, Progress, Active, Summaries, Local, Description }
}

wire! {
    pub struct SettingsVersion {
        pub at: i64,
        pub taps: u32,
        pub show_updates: bool,
        pub already_on: bool,
        pub enable: bool,
        pub remaining: Option<u32>,
    }
    pub struct SettingsUpdate {
        pub host: String,
        pub phase: SettingsUpdatePhase,
        pub not_serving: bool,
        pub progress: Option<f64>,
        pub percent: Option<i64>,
        pub action: SettingsUpdateAction,
    }
    /// The local model, sync choices and capabilities used by the summaries pane.
    pub struct SettingsSummaryInput<'a> {
        pub status: &'a str,
        pub ready: bool,
        pub web: bool,
        pub own: bool,
        pub desktop: bool,
        pub send: bool,
        pub receive: bool,
        pub chosen: bool,
        pub map: bool,
        pub can_run: bool,
        pub busy: bool,
        pub unsupported: bool,
    }
    pub struct SettingsSummaries {
        pub status: String,
        pub can_summarize: bool,
        pub map_enabled: bool,
        pub map_checked: bool,
        pub syncing: bool,
        pub send_switch: Option<bool>,
        pub receive_switch: Option<bool>,
        pub quality_disabled: bool,
        pub summary_models: bool,
    }
    pub struct SettingsDownload {
        pub state: String,
        pub partial: i64,
    }
    /// One model, including the device's download and its selection for summaries.
    pub struct SettingsModelInput {
        pub file: SettingsDownload,
        pub can_run: bool,
        pub active: bool,
        pub busy: bool,
        pub summary_only: bool,
        pub chosen: bool,
        pub ollama: bool,
        pub for_summaries: bool,
        pub summary: bool,
        pub got: i64,
        pub size: i64,
    }
    pub struct SettingsModelRow {
        pub action: Option<SettingsModelAction>,
        pub press: Option<SettingsModelPress>,
        pub detail: SettingsModelDetail,
        pub bytes: i64,
        pub disabled: bool,
        pub can_remove: bool,
        pub show_size: bool,
        pub show_model: bool,
        pub show_summary: bool,
    }
    pub struct SettingsNotifications {
        pub open_settings: bool,
        pub show_reach: bool,
        pub request: bool,
    }
    pub struct SettingsReach {
        pub ask: bool,
        pub allowed: Option<bool>,
    }
    pub struct SettingsPhoneMenu {
        pub texts: bool,
        pub rcs: bool,
    }
    /// Phone permissions and delivery readings. An unanswered request stays unknown.
    pub struct SettingsAndroidInput {
        pub beside: bool,
        pub default_app: Option<bool>,
        pub gm: bool,
        pub contacts: Option<bool>,
        pub phone: Option<bool>,
        pub rcs: bool,
        pub recent: Option<i64>,
        pub waiting: i64,
    }
    pub struct SettingsAndroid {
        pub beside: bool,
        pub explain_rcs: bool,
        pub few_texts: bool,
        pub request_default: bool,
        pub request_contacts: bool,
        pub request_phone: bool,
        pub retry: bool,
    }
    pub struct SettingsChatKeys {
        pub background: String,
        pub bubble: Option<String>,
    }
    pub struct SettingsBackground {
        pub kind: String,
        pub value: String,
    }
    pub struct SettingsDestination {
        pub id: String,
        pub parent: Option<String>,
    }
}

const DEVELOPER_TAPS: u32 = 12;

impl SettingsDownload {
    fn kept(&self) -> bool {
        self.state == "ready" || self.partial > 0
    }
}

fn hex(text: &str) -> Option<u32> {
    let word = units::trim(text).replacen('#', "", 1);
    // Match int.tryParse(radix:16) on the old six-character values, even with a sign.
    if word.len() != 6 {
        return None;
    }
    i32::from_str_radix(&word, 16).ok().map(|n| 0xff000000 | n as u32)
}

pub(super) fn background(raw: &str) -> Option<(&str, &str)> {
    if matches!(raw, "none" | "wallpaper") {
        return Some((raw, ""));
    }
    let (kind, value) = raw.split_once(':')?;
    let valid = match kind {
        "color" => hex(value).is_some(),
        "wash" => value.split(',').count() == 4 && value.split(',').all(|s| hex(s).is_some()),
        "preset" => matches!(value, "ghost" | "mist" | "sky" | "dusk" | "rose" | "dawn" | "sand" | "mint"),
        "image" => !value.is_empty(),
        _ => false,
    };
    valid.then_some((kind, value))
}

/// Also understand the native updater's messages before 0.4.0.
fn not_serving(error: &str) -> bool {
    let e = error.to_ascii_lowercase();
    e == "notserving"
        || ["ssl", "handshake", "certpath", "trust anchor", "answered 404", "unable to resolve host", "failed to connect"]
            .iter()
            .any(|part| e.contains(part))
}

calls! {
    now {
        /// The same comparison letters and straight quotes as search.
        pub fn settings_fold(text: &str) -> String {
            crate::text::fold(text).collect()
        }

        /// Follow nested destinations, stopping at a missing parent or the first repeated section.
        pub fn settings_owner(sections: Vec<SettingsDestination>, id: Option<&str>) -> Option<String> {
            let mut here = id?;
            let mut seen = std::collections::HashSet::new();
            while seen.insert(here) {
                let Some(parent) = sections.iter().find(|s| s.id == here).and_then(|s| s.parent.as_deref()) else { break };
                here = parent;
            }
            Some(here.into())
        }

        /// Prefer a built-in page over the catalog or a plugin. The host has already filtered out hidden sections.
        pub fn settings_first(groups: Vec<&str>) -> Option<u32> {
            if groups.is_empty() { return None; }
            Some(groups.iter().position(|group| !matches!(*group, "plugins" | "plugin-pages")).unwrap_or(0) as u32)
        }

        /// A folded page can depend on answers outside the app. Refresh its displayed ages once a minute.
        pub fn settings_aged(elapsed_us: i64) -> bool { elapsed_us.saturating_abs() >= 60_000_000 }

        /// Number of encrypted correspondents or computers online.
        pub fn settings_count(states: Vec<bool>) -> u32 {
            states.into_iter().filter(|on| *on).count() as u32
        }

        /// Relay named by About. Never show credentials, ports, paths or query strings.
        pub fn settings_relay(address: &str, default_hub: &str) -> Option<String> {
            if address == default_hub { return None; }
            let authority = address.split_once("://").map(|(_,rest)| rest).or_else(||address.strip_prefix("//"))
                .unwrap_or_default().split(['/', '?', '#']).next().unwrap_or_default()
                .rsplit('@').next().unwrap_or_default();
            let host = crate::relays::address::bare_host(&format!("wss://{authority}"));
            Some(if host.is_empty() { "uplinkmessenger.com".into() } else { host.trim_matches(['[',']']).into() })
        }

        /// A run starts with navigation to updates. A gap strictly greater than two seconds ends it.
        pub fn settings_version(previous: Option<SettingsVersion>, now_us: i64, store: bool, developer: bool) -> SettingsVersion {
            let (at, taps) = previous.map(|old| (old.at,old.taps)).unwrap_or_default();
            let mut out = SettingsVersion { at, taps, show_updates:false, already_on:false, enable:false, remaining:None };
            if store { return out; }
            if now_us.saturating_sub(at) > 2_000_000 { out.taps = 0; }
            out.at = now_us;
            out.show_updates = out.taps == 0;
            if developer {
                out.taps = 0;
                out.already_on = true;
            } else {
                out.taps = out.taps.saturating_add(1);
                let left = DEVELOPER_TAPS.saturating_sub(out.taps);
                if left == 0 {
                    out.taps = 0;
                    out.enable = true;
                } else if left <= 4 {
                    out.remaining = Some(left);
                }
            }
            out
        }

        /// A failed download can still have an installable release. Permission and install rows may coexist.
        pub fn settings_update(phase: &str, available: bool, progress: Option<f64>, error: Option<&str>, can_install: bool, source: &str) -> SettingsUpdate {
            use SettingsUpdatePhase::*;
            let host = if source.is_empty() { "uplinkmessenger.com".into() } else { source.replacen("https://","",1) };
            let error = error.unwrap_or_default();
            let not_serving = phase == "failed" && not_serving(error);
            let action = match phase {
                "available" | "ready" | "failed" if available => SettingsUpdateAction::Install,
                "checking" | "downloading" | "installing" | "disabled" => SettingsUpdateAction::None,
                _ => SettingsUpdateAction::Check,
            };
            let phase = match phase {
                "checking" => Checking,
                "upToDate" => Current,
                "available" => Available,
                "downloading" => Downloading,
                "ready" if !can_install || error == "needsPermission" => Permission,
                "ready" => Ready,
                "installing" => Installing,
                "failed" if error == "offline" => Offline,
                "failed" if error.contains("not signed by this app") => DifferentSignature,
                "failed" if not_serving => NotServing,
                "failed" => Failed,
                "disabled" => Disabled,
                _ => Idle,
            };
            let progress = progress.filter(|p| p.is_finite() && phase == Downloading).map(|p| p * 100.);
            SettingsUpdate { host, phase, not_serving, progress, percent:progress.map(|p| p.round() as i64), action }
        }

        /// A paired client cannot sync independently, even with a switch kept before pairing.
        pub fn settings_summaries(input: SettingsSummaryInput) -> SettingsSummaries {
            let SettingsSummaryInput { status, ready, web, own, desktop, send, receive, chosen, map, can_run, busy, unsupported } = input;
            let status = if ready { "available" } else { status };
            let sync = !web && own;
            let send_switch = (sync && desktop).then_some(send && chosen);
            let receive_switch = (sync && !desktop).then_some(receive);
            let can_summarize = receive_switch == Some(true) || matches!(status,"available"|"downloading"|"downloadable"|"unknown");
            SettingsSummaries {
                status:status.into(), can_summarize, map_enabled:chosen && can_summarize, map_checked:chosen && map,
                syncing: sync && if desktop { send } else { receive },
                send_switch, receive_switch, quality_disabled:busy || unsupported, summary_models:desktop && can_run,
            }
        }

        /// Keep a removal page on a device now using only its built-in AI.
        pub fn settings_old_models(can_run: bool, manages: bool, files: Vec<SettingsDownload>) -> bool {
            !can_run && manages && files.iter().any(SettingsDownload::kept)
        }

        /// Stop is its own control. Pressing the row must never stop an active download.
        pub fn settings_model(input: SettingsModelInput) -> SettingsModelRow {
            use SettingsModelAction as Action;
            use SettingsModelDetail as Detail;
            use SettingsModelPress as Press;
            let SettingsModelInput { file, can_run, active, busy, summary_only, chosen, ollama, for_summaries, summary, got, size } = input;
            let state = file.state.as_str();
            let partial = file.partial > 0;
            let installed = state == "ready";
            let downloading = state == "downloading";
            let selected_for_summaries = summary_only && chosen && !ollama;
            let offered = can_run && !active && !selected_for_summaries;
            let action = offered.then_some(match state {
                "downloading" => Action::Stop,
                "ready" => Action::Use,
                "failed" => Action::Retry,
                _ if partial => Action::Resume,
                _ => Action::Download,
            });
            let press = (offered && !downloading).then_some(if summary_only || for_summaries { Press::Summaries }
                else if installed { Press::Use } else { Press::Download });
            let detail = match state {
                "downloading" if got >= size => Detail::Verifying,
                "downloading" => Detail::Progress,
                "ready" if active => Detail::Active,
                "ready" if summary && !ollama => Detail::Summaries,
                "ready" => Detail::Local,
                _ if partial => Detail::Progress,
                _ => Detail::Description,
            };
            SettingsModelRow {
                action, press, detail, bytes:if downloading { got } else { file.partial },
                disabled:state == "unsupported" || (busy && !downloading),
                can_remove:installed || (!downloading && partial), show_size:!downloading && file.partial == 0,
                show_model:if can_run { !summary_only } else { file.kept() },
                show_summary:summary_only && (state != "absent" || partial),
            }
        }

        /// Routes offered on the open switchboard, including Direct before its carrier is running.
        pub fn settings_route(id: &str, own: bool, browser: bool, board: bool, direct: bool, host: bool, carriers: Vec<&str>) -> bool {
            if !own || browser { return false; }
            match id {
                "routes" | "routes-people" | "routes-lately" => true,
                "routes-relay" => carriers.contains(&"hub"),
                "routes-direct" => direct || carriers.contains(&"p2p"),
                "routes-lan" => carriers.contains(&"lan"),
                "routes-sms" => carriers.contains(&"sms"),
                "routes-lora" | "routes-check" => board,
                "host-relay" => board && host,
                _ => false,
            }
        }

        /// Android may not have answered the first request. Only a known denial should trigger a prompt.
        pub fn settings_notifications(store: bool, remote: bool, android: bool, permission: Option<bool>) -> SettingsNotifications {
            let request = permission == Some(false);
            SettingsNotifications {open_settings:!store && request,show_reach:permission.is_some() && !remote && android,request}
        }

        /// Ask about sleep only when enabling the feature, and only if Android has said it is restricted.
        pub fn settings_reach(on: bool, battery: Option<bool>) -> SettingsReach {
            SettingsReach {ask:on && battery == Some(false), allowed:if on {battery} else {None}}
        }

        /// Paired computers and standalone installs do not offer the same phone messaging actions.
        pub fn settings_phone_menu(remote: bool, store: bool, texts_off: bool, standalone: bool) -> SettingsPhoneMenu {
            SettingsPhoneMenu {texts:texts_off && !remote && !standalone,rcs:!remote && !store}
        }

        /// Unknown permission state is not a refusal. Never re-request a permission already granted.
        pub fn settings_android(input: SettingsAndroidInput) -> SettingsAndroid {
            let SettingsAndroidInput { beside, default_app, gm, contacts, phone, rcs, recent, waiting } = input;
            SettingsAndroid {
                beside:default_app.is_some() && (beside || (default_app == Some(false) && gm)),
                explain_rcs:rcs && !beside, few_texts:rcs && recent.is_some_and(|n| n < 10),
                request_default:default_app == Some(false), request_contacts:contacts == Some(false), request_phone:phone == Some(false),
                retry:waiting > 0,
            }
        }

        /// Only show the newest part of the log. Reports still carry the entire original.
        pub fn settings_log(lines: Vec<String>) -> Vec<String> {
            lines.into_iter().rev().take(120).collect()
        }

        /// These names belong to the preferences written by older phones too.
        pub fn settings_chat_keys(thread: Option<i64>) -> SettingsChatKeys {
            SettingsChatKeys {
                background: thread.map_or_else(|| "chat_bg".into(), |id| format!("chat_bg_{id}")),
                bubble: thread.map(|id| format!("bubble_{id}")),
            }
        }

        /// An absent or empty choice inherits. A broken one, like an explicit
        /// "none", is still this conversation's own and draws a plain page.
        pub fn settings_chat_background(own: &str, every: Option<&str>) -> Option<SettingsBackground> {
            let chosen = if own.is_empty() { every? } else { own };
            Some(settings_background(Some(chosen)))
        }

        pub fn settings_chat_bubble(own: Option<&str>, every: &str) -> String {
            own.filter(|id| !id.is_empty()).unwrap_or(every).into()
        }

        /// Other choices travel unchanged. A wallpaper is private to its phone,
        /// so without both pairs of colours there is nothing to send.
        pub fn settings_shared_background(kind: &str, value: &str, palette: Vec<u32>) -> Option<SettingsBackground> {
            if kind != "wallpaper" {
                return Some(SettingsBackground { kind: kind.into(), value: value.into() });
            }
            let raw = settings_background_text(kind, value, Some(palette))?;
            Some(settings_background(Some(&raw)))
        }

        /// A saved theme bubble remains selectable when switching back to Uplink.
        pub fn settings_bubble_swatches(ids: Vec<&str>, palette: bool, ghost: bool, chosen: &str) -> Vec<u32> {
            ids.into_iter().enumerate().filter_map(|(i, id)| match id {
                "wallpaper" if !palette => None,
                "theme" if ghost && chosen != "theme" => None,
                _ => Some(i as u32),
            }).collect()
        }

        /// On an unknown or broken choice a chat gets the plain background.
        pub fn settings_background(raw: Option<&str>) -> SettingsBackground {
            let (kind,value) = raw.and_then(background).unwrap_or(("none",""));
            SettingsBackground { kind:kind.into(), value:value.into() }
        }

        /// Kept choices include local pictures. A wallpaper shared over the wire travels as four colours.
        pub fn settings_background_text(kind: &str, value: &str, palette: Option<Vec<u32>>) -> Option<String> {
            match (kind, palette) {
                ("wallpaper", Some(colours)) => (colours.len() == 4).then(|| {
                    let hex:Vec<_> = colours.into_iter().map(|n| format!("#{:06X}",n & 0xffffff)).collect();
                    format!("wash:{}",hex.join(","))
                }),
                ("none" | "wallpaper", _) => Some(kind.into()),
                _ => Some(format!("{kind}:{value}")),
            }
        }

        /// The two ends of the gradient, in opaque ARGB.
        pub fn settings_background_colours(kind: &str, value: &str, dark: bool) -> Option<Vec<u32>> {
            match kind {
                "color" => Some(vec![hex(value)?; 2]),
                "wash" => {
                    let colours = value.split(',').map(hex).collect::<Option<Vec<_>>>()?;
                    if colours.len() != 4 { return None; }
                    Some(if dark { colours[2..].to_vec() } else { colours[..2].to_vec() })
                }
                _ => None,
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::json::Json;

    /// Recorded from settings_panes.dart, settings_model.dart, fold.dart and backgrounds.dart at adb5009.
    /// The translated update sentences and shared background labels are replayed through the Flutter bindings too.
    #[test]
    fn settings_panes_as_drawn() {
        let mut tap = None;
        let cases = Json::read(include_str!("../../vectors/settings_panes_v1.json")).unwrap();
        for case in cases.list().unwrap() {
            let row = case.list().unwrap();
            let text = |i: usize| row[i].str().unwrap();
            let yes = |i: usize| row[i].bool().unwrap();
            let n = |i: usize| row[i].int().unwrap();
            match text(0) {
                "tap" => {
                    let next = settings_version(tap, n(1), yes(2), yes(3));
                    assert_eq!((next.show_updates, next.enable || yes(3), next.taps as i64), (yes(4), yes(5), n(6)));
                    assert_eq!(next.already_on, text(7).contains("already on"));
                    assert_eq!(next.enable, text(7).starts_with("Developer mode is on"));
                    let remaining = match text(7).split_whitespace().next() {
                        Some("One") => Some(1),
                        Some(number) => number.parse().ok(),
                        None => None,
                    };
                    assert_eq!(next.remaining, remaining);
                    tap = Some(next);
                }
                "background" => {
                    let bg = settings_background(row[1].str());
                    assert_eq!((bg.kind.as_str(), bg.value.as_str()), (text(2), text(3)));
                    assert_eq!(settings_background_text(&bg.kind, &bg.value, None).unwrap(), text(4));
                }
                "fold" => assert_eq!(settings_fold(text(1)), text(2)),
                "owner" => {
                    let sections = [
                        ("a", Some("b")),
                        ("b", Some("c")),
                        ("c", None),
                        ("d", Some("e")),
                        ("e", Some("d")),
                        ("f", Some("missing")),
                        ("g", Some("g")),
                        ("a", Some("other")),
                    ]
                    .into_iter()
                    .map(|(id, p)| SettingsDestination { id: id.into(), parent: p.map(String::from) })
                    .collect();
                    assert_eq!(settings_owner(sections, row[1].str()).as_deref(), row[2].str());
                }
                "sealed" => {
                    let host = settings_relay(text(1), "wss://deepspaceshipping.co/hub");
                    assert_eq!(host.is_none(), text(2).contains("Uplink's relay"));
                    if let Some(h) = host {
                        assert!(text(2).contains(&format!("({h})")));
                    }
                }
                "update" => {
                    let u = settings_update(text(1), row[2].str().is_some(), row[3].real(), row[4].str(), yes(6), text(7));
                    assert_eq!(u.phase == SettingsUpdatePhase::Permission, yes(10));
                    let want = match text(11) {
                        "install" => SettingsUpdateAction::Install,
                        "check" => SettingsUpdateAction::Check,
                        "" => SettingsUpdateAction::None,
                        _ => unreachable!(),
                    };
                    assert_eq!(u.action, want);
                    assert_eq!(u.not_serving, text(9).contains("serving updates"));
                }
                "summaries" => {
                    let f = |mask: i64| n(2) & mask != 0;
                    let s = settings_summaries(SettingsSummaryInput {
                        status: text(1),
                        ready: false,
                        web: f(1),
                        own: f(2),
                        desktop: f(4),
                        send: f(8),
                        receive: f(16),
                        chosen: f(32),
                        map: true,
                        can_run: true,
                        busy: false,
                        unsupported: false,
                    });
                    assert_eq!(s.syncing, yes(3) || yes(4));
                    assert_eq!(s.can_summarize, yes(5));
                    assert_eq!(s.send_switch, yes(6).then(|| yes(8)));
                    assert_eq!(s.receive_switch, yes(7).then(|| yes(4)));
                    assert_eq!(s.map_enabled, yes(9));
                }
                "model" => {
                    let f = |mask: i64| n(2) & mask != 0;
                    let file = SettingsDownload { state: text(1).into(), partial: if f(4) { 8 } else { 0 } };
                    assert_eq!(settings_old_models(false, true, vec![file.clone()]), yes(8));
                    let m = settings_model(SettingsModelInput {
                        file,
                        can_run: f(1),
                        active: f(2),
                        busy: f(8),
                        summary_only: f(16),
                        chosen: f(32),
                        ollama: f(64),
                        for_summaries: f(128),
                        summary: f(256),
                        got: if f(512) { 12 } else { 0 },
                        size: 12,
                    });
                    let label = if text(3) == "Try again" { "Retry" } else { text(3) };
                    assert_eq!(m.action, yes(4).then(|| SettingsModelAction::named(label).unwrap()));
                    assert_eq!((m.disabled, m.can_remove, m.show_size, m.show_summary), (yes(5), yes(6), yes(7), yes(9)));
                    assert_eq!(m.show_model, if f(1) { !f(16) } else { yes(8) });
                    assert_eq!(m.press, SettingsModelPress::named(text(10)));
                    let detail = match text(11) {
                        "Verifying download…" => "Verifying",
                        "In use" => "Active",
                        "Used for summaries" => "Summaries",
                        "On this device" => "Local",
                        other => other,
                    };
                    assert_eq!(Some(m.detail), SettingsModelDetail::named(detail));
                }
                "routes" => {
                    let f = |mask: i64| n(1) & mask != 0;
                    let strings = |i: usize| row[i].list().unwrap().iter().map(|s| s.str().unwrap()).collect::<Vec<_>>();
                    let ids = [
                        "routes",
                        "routes-relay",
                        "routes-direct",
                        "routes-lan",
                        "routes-sms",
                        "routes-lora",
                        "host-relay",
                        "routes-check",
                        "routes-people",
                        "routes-lately",
                    ];
                    let visible = ids.into_iter().filter(|id| settings_route(id, f(1), f(2), f(4), f(8), f(16), strings(2))).collect::<Vec<_>>();
                    assert_eq!(visible, strings(3));
                }
                "android" => {
                    let f = |mask: i64| n(1) & mask != 0;
                    let s = |mask| f(1).then(|| f(mask));
                    let a = settings_android(SettingsAndroidInput {
                        beside: s(4).unwrap_or(false),
                        default_app: s(2),
                        gm: s(8).unwrap_or(false),
                        contacts: s(16),
                        phone: s(32),
                        rcs: f(64),
                        recent: f(128).then(|| if f(256) { 10 } else { 9 }),
                        waiting: 1,
                    });
                    assert_eq!((a.beside, a.explain_rcs, a.few_texts), (yes(2), yes(3), yes(4)));
                    assert_eq!((!a.request_default, !a.request_contacts, !a.request_phone), (yes(5), yes(6), yes(7)));
                    assert!(a.retry);
                }
                "look" => {
                    let css = row[1].str();
                    let theme = crate::look::LookColours {
                        name: "Uplink ☃".into(),
                        dark: true,
                        paper: 0,
                        surface: 0x102030,
                        ink: 0xffffff,
                        accent: 0xaa11ff,
                        font: css.map(|_| "readable".into()),
                    };
                    assert_eq!(crate::look::look_export(theme, css), text(2));
                }
                kind => panic!("unknown recording {kind}"),
            }
        }
    }

    #[test]
    fn per_chat_choices_and_shared_wallpaper_follow_the_device_recording() {
        let cases = Json::read(include_str!("../../vectors/chat_backgrounds_v1.json")).unwrap();
        let all = settings_chat_keys(None);
        assert_eq!(all.background, "chat_bg");
        assert_eq!(all.bubble, None);
        assert_eq!(settings_chat_bubble(None, "theme"), "theme");
        for row in cases.get("choices").unwrap().list().unwrap() {
            let keys = settings_chat_keys(row.get("id").unwrap().int());
            assert_eq!(Some(keys.background.as_str()), row.get_str("key"));
            assert_eq!(keys.bubble.as_deref(), row.get_str("bubbleKey"));
            let raw = row.get_str("raw").unwrap();
            assert_eq!(settings_chat_background(raw, None), row.get_str("own").map(|own| settings_background(Some(own))));
            assert_eq!(settings_chat_background(raw, row.get_str("every")), Some(settings_background(row.get_str("chosen"))));
            assert_eq!(settings_chat_bubble(row.get_str("ownBubble"), row.get_str("bubble").unwrap()), row.get_str("shown").unwrap());
        }
        for row in cases.get("shares").unwrap().list().unwrap() {
            let bg = settings_background(row.get_str("choice"));
            let palette = row.get("palette").unwrap().list().unwrap().iter().map(|n| n.int().unwrap() as u32).collect();
            let shared = settings_shared_background(&bg.kind, &bg.value, palette);
            let raw = shared.and_then(|it| settings_background_text(&it.kind, &it.value, None));
            assert_eq!(raw.as_deref(), row.get_str("share"));
        }
        let ids = ["theme", "ghost", "ink", "wallpaper", "white"];
        for row in cases.get("swatches").unwrap().list().unwrap() {
            let flag = |name| row.get(name).unwrap().bool().unwrap();
            let indices = settings_bubble_swatches(ids.to_vec(), flag("palette"), flag("ghost"), row.get_str("chosen").unwrap());
            let shown: Vec<_> = indices.into_iter().map(|i| ids[i as usize]).collect();
            let expected: Vec<_> = row.get("visible").unwrap().list().unwrap().iter().map(|it| it.str().unwrap()).collect();
            assert_eq!(shown, expected);
        }
    }

    #[test]
    fn wallpaper_is_shared_as_four_colours_and_a_private_path_never_as_a_setting() {
        assert!(settings_background_text("wallpaper", "", Some(vec![])).is_none());
        let raw = settings_background_text("wallpaper", "", Some(vec![0xff000010, 0x000020, 0xff011abc, 0xabc123])).unwrap();
        assert_eq!(raw, "wash:#000010,#000020,#011ABC,#ABC123");
        let bg = settings_background(Some(&raw));
        assert_eq!(settings_background_colours(&bg.kind, &bg.value, true), Some(vec![0xff011abc, 0xffabc123]));
        assert!(super::super::settings_accepts("set", "chat_bg", &raw));
        assert!(!super::super::settings_accepts("set", "chat_bg", "image:/private/pic"));
    }

    #[test]
    fn defaults_and_display_limits() {
        assert_eq!(settings_first(vec![]), None);
        assert_eq!(settings_first(vec!["plugin-pages", "plugins"]), Some(0));
        assert_eq!(settings_first(vec!["plugin-pages", "plugins", "phone"]), Some(2));
        assert_eq!(settings_count(vec![true, false, true]), 2);
        assert!(!settings_aged(59_999_999));
        assert!(settings_aged(-60_000_000));
        assert_eq!(settings_log((0..300).map(|i| i.to_string()).collect()), (180..300).rev().map(|i| i.to_string()).collect::<Vec<_>>());
    }
}
