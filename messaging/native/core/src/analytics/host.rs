//! Device-side usage choices, launch, event identifiers and transmission deadlines.
//! The OS supplies the clock, entropy, and the handles to screens and timers.
use super::SOON;
use crate::files::{hex, is_hex};
use crate::json::{Json, Map};
use crate::look::activity::{activity_screen, beat_elapsed, connection_at, screen_after};
use crate::{calls, json, names, patterns, wire};

pub(super) const SAVE_AFTER: i64 = 12_000;

names! {
    pub enum UsageSignal { Begin, Revoke, Resume, Heartbeat, Relay, Screen, Tap, LongPress, Background, Foreground, Platform }
    pub enum UsageConsent {Keep, Revoke, Resume}
    pub enum UsageOwnerAction {SignOut, Reset, Flush}
    pub enum UsageFocus {Stay, Launch, ReturnToApp, Leave, Send}

    pub enum UsageDelivery { Local, Skip, Sent, Failed }
}
wire! {
    /// All instants in this session are epoch microseconds.
    pub struct UsageTimeline {
        pub front:Option<i64>,pub away:Option<i64>,pub screen:Option<i64>,pub input:Option<i64>,
        pub up:bool,pub lost:Option<i64>,
    }
    pub struct UsageObservation {
        pub signal:UsageSignal,pub at:i64,pub enabled:bool,pub opened:bool,pub call:bool,pub failures:u32,
        pub name:String,pub previous:String,pub label:Option<String>,
    }
    pub struct UsageMoment {
        pub timeline:UsageTimeline,pub focus:UsageFocus,pub event:Option<UsageOpening>,
    }
    pub struct UsageRoute {pub first:bool,pub active:bool,pub popup:bool,pub transparent:bool}
    pub struct UsageLayers {pub page:Option<u32>,pub sheet:Option<u32>}

    pub struct UsageStart<'a> {
        pub ran: &'a str,
        pub version: &'a str,
        pub named: bool,
        pub install: &'a str,
        pub legacy: &'a str,
        pub identified: bool,
        pub acknowledged: &'a str,
        pub sharing: bool,
        pub startup: Option<i64>,
    }
    pub struct UsageLaunch {
        pub clear:Vec<String>,pub version:bool,pub installed:bool,pub updated:bool,pub elapsed:Option<i64>,
    }
    pub struct UsageDevice {
        pub platform:String,pub os:String,pub device:String,pub mode:String,
    }
    pub struct UsageEnvironment<'a> {
        pub hardware: UsageDevice,
        pub version: &'a str,
        pub language: &'a str,
        pub country: Option<&'a str>,
        pub screen: &'a str,
        pub sheet: Option<&'a str>,
        pub os_version: &'a str,
        pub offset: f64,
        pub build: i64,
    }
    pub struct UsageOpening {
        pub event: String,
        pub props: String,
    }
    pub struct UsageAccess {
        pub enabled: bool,
        pub recording: bool,
    }
    pub struct UsageOptions {
        pub key:String,pub default_on:bool,pub keep:i64,pub soon:i64,pub heartbeat:i64,
        pub timeout:i64,pub connect:i64,pub response:u32,pub label:u32,pub parents:u32,pub widgets:u32,pub extra:u32,
    }
}

impl UsageTimeline {
    fn observe(&mut self, input: UsageObservation) -> (UsageFocus, Option<UsageOpening>) {
        use UsageSignal::*;
        let at = input.at;
        let elapsed = |instant: i64| at.saturating_sub(instant);
        let seconds = |instant| elapsed(instant) / 1_000_000;
        let beat = |away| {
            let front_ms = self.front.map_or(0, |start| elapsed(start) / 1000);
            beat_elapsed(front_ms, self.input.map(elapsed), away, input.call, input.enabled, input.opened)
        };
        let mut focus = UsageFocus::Stay;
        let mut emitted = None;
        let mut emit = |name: &str, props: Json| {
            emitted = Some(UsageOpening { event: name.into(), props: props.to_string() });
        };
        let name = input.name.as_str();
        match input.signal {
            Begin => self.front = Some(at),
            Revoke => {
                self.front = None;
                self.screen = None;
                self.input = None;
                self.up = false;
                self.lost = None;
            }
            Resume => {
                self.front = Some(at);
                self.screen = Some(at);
            }
            Heartbeat => {
                let reading = beat(self.away.is_some());
                if reading.capture {
                    self.front = reading.front.then_some(at);
                    emit(
                        "app_active",
                        json!({"in_call":input.call,"in_front":reading.front,"foreground_ms":reading.elapsed,"recent_input":reading.recent}),
                    );
                }
            }
            Relay => {
                let relay = connection_at(name, input.enabled && input.opened, self.up, self.lost, at, 1_000_000);
                self.up = relay.up;
                self.lost = relay.lost;
                if let Some(state) = relay.change {
                    emit("relay_connection", json!({"state":state}).and("after_s", relay.after));
                }
            }
            Screen => {
                let event = screen_after(name, &input.previous, self.screen.map(seconds));
                if event.changed {
                    self.screen = Some(at);
                    emit(
                        "$screen",
                        json!({"$screen_name":name,"screen_group":event.group})
                            .and("previous_screen", event.previous)
                            .and("previous_screen_s", event.seconds),
                    );
                }
            }
            Tap | LongPress => {
                self.input = Some(at);
                let control = input.label.as_ref().map_or_else(|| name.to_owned(), |label| format!("{name}: {label}"));
                emit(
                    if input.signal == Tap { "tap" } else { "long_press" },
                    json!({"where":name}).and("label", input.label).and("control", Some(control)),
                );
            }
            Background | Foreground | Platform => {
                let front = if input.signal == Platform {
                    let state = crate::start::host::app_foreground(Some(name));
                    if state.seen && !state.front {
                        return (focus, None);
                    }
                    state.front
                } else {
                    input.signal == Foreground
                };
                focus = usage_focus(front, input.opened, self.away.is_some(), input.failures);
                match focus {
                    UsageFocus::Stay => {}
                    UsageFocus::Launch => self.away = None,
                    UsageFocus::ReturnToApp => {
                        let away = self.away.take().map(seconds);
                        self.front = Some(at);
                        self.screen = self.screen.map(|_| at);
                        emit("app_foregrounded", json!({"away_s":away}));
                    }
                    UsageFocus::Send | UsageFocus::Leave => {
                        self.away = Some(at);
                        let reading = beat(true);
                        self.front = None;
                        emit("app_backgrounded", json!({"foreground_ms":reading.elapsed}).and("screen_s", self.screen.map(seconds)));
                    }
                }
            }
        }
        (focus, emitted)
    }
}

impl UsageEnvironment<'_> {
    /// Device defaults precede caller properties in the stored event.
    pub(super) fn metadata(&self) -> Map {
        let device = &self.hardware;
        let mut props = Map::default();
        if !self.screen.is_empty() {
            props.set("$screen_name", self.screen);
            props.set("screen_group", activity_screen(self.screen, "", None, 0).group);
        }
        if let Some(sheet) = self.sheet {
            props.set("sheet", sheet);
        }
        props.set("platform", device.platform.as_str());
        props.set("mode", device.mode.as_str());
        props.set("app_version", self.version);
        props.set("$app_version", self.version);
        props.set("$os", device.os.as_str());
        if !self.os_version.is_empty() {
            props.set("$os_version", self.os_version);
        }
        props.set("$device_type", device.device.as_str());
        props.set("language", self.language);
        if let Some(country) = self.country {
            props.set("country", country);
        }
        props.set("utc_offset", self.offset);
        if self.build > 0 {
            props.set("app_build", self.build);
        }
        props
    }
}

const PLUMBING: &[&str] = &[
    "Builder",
    "StatefulBuilder",
    "ListenableBuilder",
    "AnimatedBuilder",
    "ValueListenableBuilder",
    "StreamBuilder",
    "FutureBuilder",
    "TweenAnimationBuilder",
    "KeyedSubtree",
    "Container",
    "AnimatedContainer",
    "AnimatedSwitcher",
    "AnimatedOpacity",
    "AnimatedScale",
    "AnimatedPadding",
    "AnimatedAlign",
    "AnimatedSize",
    "Focus",
    "FocusScope",
    "FocusableActionDetector",
    "Actions",
    "Shortcuts",
    "GestureDetector",
    "RawGestureDetector",
    "Listener",
    "MouseRegion",
    "Scrollable",
    "SingleChildScrollView",
    "ListView",
    "GridView",
    "CustomScrollView",
    "PageView",
    "NotificationListener",
    "ScrollConfiguration",
    "RepaintBoundary",
    "Visibility",
    "SafeArea",
    "Hero",
    "Dismissible",
    "Draggable",
    "DragTarget",
    "LongPressDraggable",
    "ReorderableListView",
    "Tooltip",
    "Text",
    "RichText",
    "DefaultTextStyle",
    "IconTheme",
    "Image",
    "HapticTarget",
    "HapticsProvider",
    "GlassBackdrop",
    "FieldSlot",
    "PageStorage",
    "Title",
    "Semantics",
    "ExcludeSemantics",
    "MergeSemantics",
    "Offstage",
    "TickerMode",
    "AnimatedList",
    "SliverList",
    "Overlay",
    "OverlayPortal",
    "Directionality",
    "HoverTip",
    "RawScrollbar",
    "Scrollbar",
    "GlowingOverscrollIndicator",
    "StretchingOverscrollIndicator",
    "ExcludeFocus",
    "_SelectionKeepAlive",
    "AutomaticKeepAlive",
    "KeepAlive",
    "WindowDragArea",
    "SettingsFindableMark",
    "SettingsRise",
    "IconTap",
    "SettingRow",
    "SettingRowBox",
    "Pick",
    "GoWord",
    "_PanePage",
    "PaneRoot",
    "_Base",
    "UsageScreen",
    "UsageName",
    "Glacier",
    "_Glacier",
    "_ModalScope",
    "_OverlayEntryWidget",
    "_ActionsScope",
    "_FocusScopeWithExternalFocusNode",
    "_PageStorageScope",
    "_EdgeFade",
    "_Scrollbar",
    "_DensityPreview",
    "_ClearButton",
    "_Presence",
    "_PopoverEars",
    "_MenuPanel",
    "_MenuGlass",
    "_MenuRow",
    "_Channel",
    "_ToastItem",
];
patterns! { FRAME = r"package:ghost_messaging/[^\s:)]+\.dart:[0-9]+"; }

fn stamp(mut ms: i64, entropy: &[u8]) -> String {
    let Ok(mut bytes): Result<[u8; 16], _> = entropy.try_into() else { return String::new() };
    for b in bytes[..6].iter_mut().rev() {
        *b = ms as u8;
        ms /= 256;
    }
    bytes[6] = (bytes[6] & 15) | 0x70;
    bytes[8] = (bytes[8] & 63) | 0x80;
    let h = hex(&bytes);
    format!("{}-{}-{}-{}-{}", &h[..8], &h[8..12], &h[12..16], &h[16..20], &h[20..])
}

calls! {
    now{
        pub fn usage_transition(prior:Option<UsageTimeline>,input:UsageObservation)->UsageMoment{
            let mut timeline=prior.unwrap_or(UsageTimeline{front:None,away:None,screen:None,input:None,up:false,lost:None});
            let (focus,event)=timeline.observe(input);
            UsageMoment{timeline,focus,event}
        }
        pub fn usage_access(ci: bool, project: bool, custom: bool, sharing: bool, opened: bool) -> UsageAccess {
            let enabled = !ci && (project || custom) && sharing;
            UsageAccess { enabled, recording: enabled && opened }
        }
        /// After migration, emit at most one install/update followed by the opening.
        pub fn usage_opening(launch: UsageLaunch, environment: UsageEnvironment, ran: &str, at: &str) -> Vec<UsageOpening> {
            let device = environment.hardware;
            let platform = device.platform.as_str();
            let version = environment.version;
            let mut events = Vec::new();
            let mut emit = |event: &str, props: Json| events.push(UsageOpening { event: event.into(), props: props.to_string() });
            if launch.installed {
                let first = json!({"first_app_version": version, "first_platform": platform, "first_seen": at});
                emit("app_installed", json!({"$set_once": first}));
            } else if launch.updated {
                emit("app_updated", json!({"previous_version": ran}));
            }
            let person = json!({"platform": platform, "app_version": version, "mode": device.mode, "language": environment.language})
                .and("country", environment.country);
            emit("app_opened", json!({"$set": person}).and("startup_ms", launch.elapsed));
            events
        }
        /// An opt-in never backfills the interval without consent.
        pub fn usage_consent(was:bool,sharing:bool,enabled:bool,opened:bool)->UsageConsent{
            if was==sharing { UsageConsent::Keep }
            else if !sharing { UsageConsent::Revoke }
            else if enabled && opened { UsageConsent::Resume }
            else { UsageConsent::Keep }
        }
        /// Send the sign-out event under the old id before retiring it.
        /// Only the comparison crosses the bridge, never a username.
        pub fn usage_owner_actions(same:bool,named:bool,enabled:bool,opened:bool)->Vec<UsageOwnerAction>{
            if same {return vec![]}
            let mut actions=vec![];
            if !named {actions.push(UsageOwnerAction::SignOut)}
            actions.push(UsageOwnerAction::Reset);
            if enabled&&opened {actions.push(UsageOwnerAction::Flush)}
            actions
        }
        pub fn usage_focus(front:bool,opened:bool,away:bool,failures:u32)->UsageFocus{
            match (front,opened,away) {
                (true,false,_)=>UsageFocus::Launch,
                (true,true,true)=>UsageFocus::ReturnToApp,
                (false,_,false) if failures==0=>UsageFocus::Send,
                (false,_,false)=>UsageFocus::Leave,
                _=>UsageFocus::Stay,
            }
        }

        /// The first route is the frame. Its visible page reports independently.
        pub fn usage_layers(routes:Vec<UsageRoute>)->UsageLayers {
            let mut page=None;
            let mut sheet=None;
            for (index,route) in routes.iter().enumerate().filter(|(_,r)|r.active) {
                if route.first {page=None}
                else if route.popup || route.transparent {sheet=Some(index as u32)}
                else {page=Some(index as u32)}
            }
            UsageLayers{page,sheet}
        }
        pub fn usage_widget(runtime:&str)->Option<String>{
            let name=runtime.split('<').next()?;
            if name.starts_with("minified:") || name.starts_with("Glacier") || name.starts_with("_Glacier") || PLUMBING.contains(&name){
                return None
            }
            Some(name.to_string())
        }
        pub fn usage_elapsed(ms:i64)->bool{(0..600_000).contains(&ms)}
        /// After a sign-out or revocation a successful send can still count
        /// for local feedback but must not enter the next account's queue.
        pub fn usage_delivery(tracking:bool,current:bool,owner:bool,accepted:bool)->UsageDelivery{
            use UsageDelivery::*;
            match (tracking && current && owner,accepted) {
                (false,true)=>Local,(false,false)=>Skip,(true,true)=>Sent,(true,false)=>Failed,
            }
        }
        pub fn usage_options(store:bool)->UsageOptions {
            UsageOptions {key:if store {"analytics_store_opt_in"}else{"analytics_share"}.into(),default_on:!store,
                keep:SAVE_AFTER,soon:SOON,heartbeat:240_000,timeout:30_000,connect:15_000,response:64*1024,
                label:60,parents:40,widgets:240,extra:60}
        }
        pub fn usage_launch(input: UsageStart) -> UsageLaunch {
            let UsageStart { ran, version, named, install, legacy, identified, acknowledged, sharing, startup } = input;
            let installed=ran.is_empty() && install.is_empty() && legacy.is_empty() && !named;
            let mut clear=Vec::new();
            if !legacy.is_empty(){clear.push("analytics_install_id".to_owned());}
            if identified{clear.push("analytics_identified".to_owned());}
            if let Some(ids)=Json::read(acknowledged) {
                for key in super::usage_firsts(){
                    if ids.get_str(&key).is_some_and(|s|!s.is_empty() && !is_hex(s,32)){clear.push(key);}
                }
            }
            if !sharing{clear.push("analytics_pseudonym_v1".to_owned());}
            UsageLaunch{clear,version:version!=ran,installed,updated:!installed && ran!=version,elapsed:startup.filter(|&n|usage_elapsed(n))}
        }
        pub fn usage_hardware(platform:&str,mobile:bool,browser:bool,paired:bool,texts:bool,standalone:bool)->UsageDevice{
            let (platform,os)=match platform{
                "web"=>("web","Web"),"android"=>("android","Android"),"ios"=>("ios","iOS"),
                "macos"=>("mac","Mac OS X"),"windows"=>("windows","Windows"),_=>("linux","Linux"),
            };
            let mode=if browser{"browser"}else if paired{"paired"}else if texts{"own+texts"}else if standalone{"own"}else{"phone"};
            UsageDevice{platform:platform.into(),os:os.into(),device:if mobile || matches!(platform,"ios"|"android"){"Mobile"}else{"Desktop"}.into(),mode:mode.into()}
        }
        pub fn usage_country(regions:Vec<&str>)->Option<String>{
            regions.iter().map(|s|s.to_uppercase()).find(|s|s.len()==2 && s.bytes().all(|b|b.is_ascii_uppercase()))
        }
        pub fn usage_timestamp(ms:i64,entropy:&[u8])->String {stamp(ms,entropy)}
        pub fn usage_valid_owner(id:&str)->bool {is_hex(id,32)}
        pub fn usage_pseudonym(entropy:&[u8])->String {if entropy.len()==16{hex(entropy)}else{String::new()}}
        pub fn usage_due(failures:u32,due:Option<i64>,requested:i64)->bool {
            due.is_none_or(|prior|failures==0 && requested<prior)
        }
        pub fn usage_frame(stack:&str)->String {
            let clean:String=stack.chars().map(|c|if crate::text::is_gap(c){' '}else{c}).collect();
            FRAME.first(&clean).map_or_else(String::new,|r|clean[r].replacen("package:ghost_messaging/","lib/",1))
        }
        pub fn usage_error(known:Vec<&str>,kind:&str,place:&str)->Option<String>{
            let key=format!("{kind}@{place}");
            (known.len()<20 && !known.contains(&key.as_str())).then_some(key)
        }
        /// Construct a relay batch including the already pseudonymous queued events.
        pub fn usage_envelope(key:&str,at:&str,items:Vec<&str>)->Option<String> {
            let batch=items.into_iter().map(Json::read).collect::<Option<Vec<_>>>()?;
            Some(json!({"api_key":key,"sent_at":at,"batch":Json::List(batch)}).to_string())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn lifecycle_timestamps_and_properties_match_host() {
        let data = Json::read(include_str!("../../vectors/analytics_presence_v7.json")).unwrap();
        let mut prior = None;
        for row in data.list().unwrap() {
            let v = row.list().unwrap();
            let input = UsageObservation {
                signal: UsageSignal::named(v[0].str().unwrap()).unwrap(),
                at: v[1].int().unwrap(),
                enabled: v[2].bool().unwrap(),
                opened: v[3].bool().unwrap(),
                call: v[4].bool().unwrap(),
                failures: u32::from(v[5].bool().unwrap()),
                name: v[6].str().unwrap().into(),
                previous: v[7].str().unwrap().into(),
                label: v[8].str().map(str::to_owned),
            };
            if matches!(input.signal, UsageSignal::Foreground | UsageSignal::Background) {
                let platform = UsageObservation {
                    signal: UsageSignal::Platform,
                    name: if input.signal == UsageSignal::Foreground { "resumed" } else { "hidden" }.into(),
                    ..input.clone()
                };
                assert_eq!(usage_transition(prior.clone(), platform.clone()), usage_transition(prior.clone(), input.clone()));
                let inactive = usage_transition(prior.clone(), UsageObservation { name: "inactive".into(), ..platform });
                assert!(inactive.event.is_none());
                assert_eq!(inactive.focus, UsageFocus::Stay);
            }
            let step = usage_transition(prior, input);
            assert_eq!(Some(step.focus), UsageFocus::named(v[9].str().unwrap()));
            assert_eq!(step.event.as_ref().map(|e| e.event.as_str()), v[10].str());
            assert_eq!(step.event.as_ref().map_or("{}", |e| e.props.as_str()), v[11].str().unwrap());
            let t = step.timeline;
            // This older fixture stored the relay loss alone in epoch milliseconds.
            let lost_ms = t.lost.map(|at| at / 1000);
            assert_eq!(json!([t.front, t.away, t.screen, t.input, t.up, lost_ms]), v[12]);
            prior = Some(t);
        }
    }

    #[test]
    fn lifecycle_durations_use_the_elapsed_interval_before_rounding() {
        // DateTime.difference on the release clock, at either side of second and heartbeat boundaries.
        use UsageSignal::*;
        let data = Json::read(include_str!("../../vectors/usage_elapsed_v1.json")).unwrap();
        for row in data.list().unwrap() {
            let fields = row.list().unwrap();
            let start = fields[0].int().unwrap();
            let end = fields[1].int().unwrap();
            let input = |signal, name: &str, at| UsageObservation {
                signal,
                name: name.to_owned(),
                at,
                enabled: true,
                opened: true,
                call: false,
                failures: 0,
                previous: "home".to_owned(),
                label: None,
            };
            let mut prior = None;
            for (signal, name) in [(Begin, ""), (Screen, "chat"), (Tap, "new"), (Relay, "up"), (Relay, "down")] {
                prior = Some(usage_transition(prior, input(signal, name, start)).timeline);
            }
            assert_eq!(prior.as_ref().unwrap().lost, Some(start));
            let props = |signal, name| {
                let event = usage_transition(prior.clone(), input(signal, name, end)).event.unwrap();
                Json::read(&event.props).unwrap()
            };
            let beat = props(Heartbeat, "");
            assert_eq!(beat.get("foreground_ms"), Some(&fields[2]));
            assert_eq!(props(Background, "").get("foreground_ms"), Some(&fields[2]));
            assert_eq!(props(Screen, "settings").get("previous_screen_s"), Some(&fields[3]));
            assert_eq!(props(Relay, "up").get("after_s"), Some(&fields[4]));
            assert_eq!(beat.get("recent_input"), Some(&fields[5]));
        }
    }

    #[test]
    fn lifecycle_uses_only_local_state_and_consent() {
        let rows = include_str!("../../vectors/usage_state_v1.txt");
        assert_eq!(rows.lines().count(), 256);
        for (i, line) in rows.lines().enumerate() {
            let bit = |n: usize| i & (1usize << n) != 0;
            let enabled = bit(1) && bit(2);
            let consent = usage_consent(bit(0), bit(1), enabled, !bit(3));
            let actions = usage_owner_actions(bit(4), bit(5), enabled, !bit(3));
            let actions = actions
                .iter()
                .map(|a| match a {
                    UsageOwnerAction::SignOut => "out",
                    UsageOwnerAction::Reset => "reset",
                    UsageOwnerAction::Flush => "flush",
                })
                .collect::<Vec<_>>()
                .join(",");
            let focus = |front| match usage_focus(front, !bit(3), bit(6), u32::from(bit(7))) {
                UsageFocus::Stay => "stay",
                UsageFocus::Launch => "launch",
                UsageFocus::ReturnToApp => "return",
                UsageFocus::Leave => "leave",
                UsageFocus::Send => "send",
            };
            assert_eq!(format!("{consent:?}|{actions}|{}|{}", focus(false), focus(true)).to_lowercase(), line, "{i}");
        }
    }
    #[test]
    fn original_host() {
        let cases = Json::read(include_str!("../../vectors/usage_host_v1.json")).unwrap();
        for example in cases.get("traces").unwrap().list().unwrap() {
            let [trace, expected] = example.list().unwrap() else { panic!() };
            assert_eq!(usage_frame(trace.str().unwrap()), expected.str().unwrap());
        }
        let entropy: Vec<_> = (0..16).collect();
        for example in cases.get("ids").unwrap().list().unwrap() {
            let [ms, expected] = example.list().unwrap() else { panic!() };
            assert_eq!(stamp(ms.int().unwrap(), &entropy), expected.str().unwrap());
        }
        for example in cases.get("plumbing").unwrap().list().unwrap() {
            let [name, expected] = example.list().unwrap() else { panic!() };
            let name = name.str().unwrap();
            assert_eq!(name.starts_with("Glacier") || name.starts_with("_Glacier") || PLUMBING.contains(&name), expected.bool().unwrap());
        }
    }
    #[test]
    fn a_relaunch_keeps_only_current_acknowledgements() {
        let ids = r#"{"analytics_ack_first_message_at":"earlier","analytics_ack_first_friend_at":"1234567890abcdef1234567890abcdef"}"#;
        let launch = usage_launch(UsageStart {
            ran: "0.16.6",
            version: "next",
            named: false,
            install: "",
            legacy: "old",
            identified: false,
            acknowledged: ids,
            sharing: true,
            startup: Some(600_000),
        });
        assert_eq!(launch.clear, ["analytics_install_id", "analytics_ack_first_message_at"]);
        assert!(launch.updated && !launch.installed && launch.elapsed.is_none());
        assert!(!usage_due(1, Some(200), 100));
        assert!(!usage_due(0, Some(100), 200));
        assert!(usage_due(0, Some(200), 100));
    }

    #[test]
    fn navigation_and_consent_recordings() {
        let mut lines = include_str!("../../vectors/usage_routes_v1.txt").lines();
        for n in 0..256 {
            let routes = [0, 4]
                .into_iter()
                .map(|i| UsageRoute { first: n & (1 << i) != 0, popup: n & (2 << i) != 0, transparent: n & (4 << i) != 0, active: n & (8 << i) != 0 })
                .collect();
            let plan = usage_layers(routes);
            let index = |slot: Option<u32>| slot.map_or(-1, i64::from);
            assert_eq!(format!("{} {}", index(plan.sheet), index(plan.page)), lines.next().unwrap());
        }
        for n in 0..16 {
            let action = usage_delivery(n & 1 != 0, n & 2 != 0, n & 4 != 0, n & 8 != 0);
            assert_eq!(format!("{action:?}"), lines.next().unwrap());
        }
        for t in [-1, 0, 20, 599999, 600000] {
            assert_eq!(usage_elapsed(t).to_string(), lines.next().unwrap());
        }
        for widget in ["_ComposerBar", "GlacierTile", "_GlacierKey", "minified:a", "Home<String>", "Builder", "Home"] {
            assert_eq!(usage_widget(widget).as_deref().unwrap_or("-"), lines.next().unwrap());
        }
        assert!(lines.next().is_none());
    }
}
