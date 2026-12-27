//! What to do with a profile before its first screen and before opening a connection.
use crate::files::is_hex;
use crate::running::Kept;
use crate::{calls, names, wire};

names! {
    pub enum StoreProblem { Unavailable, Keychain, Lost }
    pub enum StoreAction { Retry, Refuse, WipePage }
    pub enum RouteStart { All, Hub, None }
}

wire! {
    pub struct OpeningChoices<'a> {
        pub usable: bool,
        pub skipped: bool,
        pub setting_up: bool,
        pub onboarded: bool,
        pub pass: bool,
        pub started: bool,
        pub store: bool,
        pub alpha: &'a str,
        pub seen: &'a str,
        pub version: &'a str,
    }
    pub struct FirstScreen {
        pub opens: bool,
        pub first: bool,
        pub changes: Vec<Kept>,
    }
    pub struct ReplacedDevice {
        pub device: String,
        pub at: i64,
    }
    pub struct Installation {
        pub device: String,
        pub replaced: Option<ReplacedDevice>,
        pub changes: Vec<Kept>,
    }
}

calls! {
    now {
        /// A computer with an account of its own can still show a phone's texts.
        pub fn computer_alone(linked: bool, adopted: bool, named: bool) -> bool {
            !linked || (!adopted && named)
        }
        /// A locked keychain can require the person's permission again.
        pub fn store_failed(problem: StoreProblem, page: bool, attempt: i64, tries: i64) -> StoreAction {
            match problem {
                StoreProblem::Unavailable if attempt < tries => StoreAction::Retry,
                StoreProblem::Lost if page => StoreAction::WipePage,
                _ => StoreAction::Refuse,
            }
        }
        /// Delay in microseconds before the next load, or no further reads.
        pub fn store_retry(problem: StoreProblem, attempt: i64, tries: Option<i64>, apart: Option<i64>) -> Option<i64> {
            (store_failed(problem, false, attempt, tries.unwrap_or(3)) == StoreAction::Retry)
                .then_some(apart.unwrap_or(400_000))
        }
        pub fn username_due(due: bool, named: bool) -> bool { due && !named }

        /// A phone without texts passes them by unless the person is still setting them up.
        pub fn first_screen(choices: OpeningChoices) -> FirstScreen {
            let OpeningChoices { usable, skipped, setting_up, onboarded, pass, started, store, alpha, seen, version } = choices;
            let skip = pass || (!started && !usable && !skipped && !setting_up);
            let first = (skip || started) && !onboarded;
            let mut changes = Vec::new();
            let mut set = |name: &str,value: &str| changes.push(Kept { name:name.into(), value:value.into() });
            if skip { set("texts_skipped","on"); }
            if first {
                set("account_due","on");
                if !store && alpha.is_empty() { set("alpha_invite","due"); }
            }
            if skip || started {
                set("onboarded","on");
                if seen.is_empty() { set("changelog_seen", version); }
            }
            FirstScreen { opens: usable || skipped || skip, first, changes }
        }

        /// An install restored here replaces a device only when the key store answered.
        pub fn installation(device: &str, previous: &str, node_id: &str, has_node: Option<bool>, fresh: &str, now: i64) -> Installation {
            let mut changes = Vec::new();
            let mut set = |name: &str,value: &str| changes.push(Kept { name:name.into(), value:value.into() });
            let restored = is_hex(device,32) && !node_id.is_empty() && has_node==Some(false);
            let replaced = if restored {
                set("hub_device_was",&format!("{device}:{now}"));
                for name in ["p2p_id","p2p_card","p2p_told"] { set(name,""); }
                Some(ReplacedDevice {device:device.into(),at:now})
            } else { replaced_device(previous) };
            let device = if (restored || !is_hex(device,32)) && is_hex(fresh,32) {
                set("hub_device",fresh);
                fresh
            } else { device };
            Installation { device:device.into(),replaced,changes }
        }

        /// Builds served from a subfolder have the hub beside their app folder.
        pub fn page_hub(built: &str, secure: bool, authority: &str, path: &str) -> String {
            if !built.is_empty() { return built.into(); }
            let before = path.rsplit_once("/app/").map(|(a,_)|a).or_else(||path.strip_suffix("/app")).unwrap_or("");
            let scheme = if secure { "wss" } else { "ws" };
            format!("{scheme}://{authority}{before}/hub")
        }
        pub fn routes_start(on: bool, peers: bool, wanted: bool, hub_off: bool) -> RouteStart {
            if on && peers { RouteStart::All } else if wanted && !hub_off { RouteStart::Hub } else { RouteStart::None }
        }
    }
}

pub(super) fn replaced_device(was: &str) -> Option<ReplacedDevice> {
    let (device, at) = was.split_once(':')?;
    is_hex(device, 32).then_some(())?;
    Some(ReplacedDevice { device: device.into(), at: crate::text::units::integer(at)? })
}
