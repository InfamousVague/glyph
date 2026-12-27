//! Host lifecycle. Replies to asynchronous address or runner probes must still match the current settings.
use crate::json::Json;
use crate::relays::address::{Hosted, canonical, is_ghost_relay, tidy};
use crate::text::units;
use crate::{calls, names, wire};

names! {
    pub enum HostingAction { Idle, Start, Pause, PauseLater, StopWatching, CheckAddress }
    pub enum HostMove { Wait, HandOver, SendSettings, TakeBack, CheckSettings, Start, ReadTime }
    pub enum HostChannel { Idle, Open, Close, CheckNode }
    pub enum HostStage { Off, Starting, Up, Failed }
    pub enum HostSignal { Begin, Seat, Moved, Runner, ReturnHome, Address, Started, Published, Stopping, Stop, Failed, Away, Network }
}
wire! {
    pub struct HostLifecycle {
        pub phase:HostStage,pub elsewhere:bool,pub other_runs:bool,pub off_network:bool,pub background:bool,
    }
    pub struct HostObservationStep {
        pub signal:HostSignal,pub home:Option<bool>,pub runner:Option<bool>,pub online:Option<bool>,pub away:Option<bool>,
        pub seat:bool,pub missing_pass:bool,pub phone:bool,pub enabled:bool,pub running:bool,pub starting:bool,pub wifi_only:Option<bool>,
    }
    pub struct HostAccess {
        pub enabled:bool,pub set_up:bool,pub may_hand_over:bool,pub clear_shared:bool,
    }
    pub struct HostTransition {
        pub state:HostLifecycle,pub action:HostingAction,pub delay:Option<i64>,pub wait:Option<i64>,pub event:Option<String>,pub notify:bool,
    }
    pub struct HostChoiceChange { pub value:String, pub event:String }
    pub struct HostRoomReading {pub key:String,pub disk:i64,pub up:i64,pub down:i64}
    pub struct HostReadings {
        pub disk:Vec<super::control::HostBytes>,pub traffic:Vec<super::control::HostBytes>,pub events:Vec<String>,pub counters:HostCounters,
    }
    pub struct HostPublication {
        pub id:Option<String>,pub via:String,pub canonical:String,pub own:Option<String>,pub direct:Option<String>,pub mine:bool,
    }
    pub struct HostPublicationInput {
        pub live:Option<String>,pub saved:String,pub via:String,pub fallback:String,pub node:Option<String>,pub up:bool,pub current:Option<String>,
    }
    /// Milliseconds. The host owns each clock and reports when it fires.
    pub struct HostTimings {
        pub handover:i64,
        pub away:i64,
        pub look:i64,
        pub addresses:i64,
        pub door:i64,
        pub dial:i64,
        pub hop:i64,
        pub recheck:i64,
        pub write:i64,
    }
    /// Bounds for the device relay, including its federation and local door.
    pub struct HostDefaults {
        pub port:i64,
        pub connections:i64,
        pub held:i64,
        pub history:i64,
        pub wire_most:i64,
        pub wire_each:i64,
        pub signs:i64,
        pub new_signs:i64,
        pub homes_own:i64,
        pub homes_others:i64,
        pub door_most:i64,
        pub door_each:i64,
        pub door_through:i64,
        pub via_queue:i64,
        pub links:i64,
        pub peers:i64,
        pub addresses:i64,
        pub missing_weight:i64,
    }
    pub struct HostObservation {
        pub configured:bool,
        pub phone:bool,
        pub wifi_only:bool,
        pub on:bool,
        pub background:bool,
        pub running:bool,
        pub away:bool,
        pub online:Option<bool>,
    }
    pub struct HostPosition {
        pub home:bool,
        pub running:bool,
        pub starting:bool,
        pub away:bool,
        pub holding:bool,
        pub used:bool,
        pub at:Option<i64>,
        pub sent:String,
    }
    pub struct HostCounters {
        pub month:String,
        pub capped:bool,
        pub low:bool,
    }
}

pub(super) const TIMINGS: HostTimings = HostTimings {
    handover: 15_000,
    away: 60_000,
    look: 2_000,
    addresses: 30_000,
    door: 5_000,
    dial: 10_000,
    hop: 5_000,
    recheck: 5_000,
    write: 30_000,
};

pub(super) const DEFAULTS: HostDefaults = HostDefaults {
    port: 7787,
    connections: 200,
    held: 24 << 20,
    history: 8 << 20,
    wire_most: 16 << 20,
    wire_each: 4 << 20,
    signs: 2000,
    new_signs: 200,
    homes_own: 1000,
    homes_others: 1000,
    door_most: 64,
    door_each: 8,
    door_through: 3,
    via_queue: 8 << 20,
    links: 4,
    peers: 16,
    addresses: 4,
    missing_weight: 1,
};

// Only observed events advance the state. In particular, a timer fired while
// opening a socket must see the current hub, not the hub that armed it.
fn advance(state: HostLifecycle, input: HostObservationStep) -> HostTransition {
    use HostSignal::*;
    let mut step = HostTransition { state, action: HostingAction::Idle, delay: None, wait: None, event: None, notify: false };
    let state = &mut step.state;
    match input.signal {
        Begin => state.phase = HostStage::Starting,
        Seat | Moved => {
            if input.home == Some(false) {
                state.elsewhere = true;
                step.delay = Some(TIMINGS.look);
                if input.signal == Seat {
                    state.phase = HostStage::Off;
                }
            } else if input.signal == Seat {
                state.elsewhere = false;
                step.wait = Some(TIMINGS.handover);
            }
        }
        Runner => {
            let other = input.runner == Some(true);
            step.notify = state.other_runs != other;
            state.other_runs = other;
        }
        ReturnHome => {
            state.elsewhere = false;
            step.notify = true;
        }
        Address => {
            let offline = input.online == Some(false);
            if offline {
                if !state.off_network {
                    step.event = Some("offNetwork".into());
                }
                step.action = HostingAction::Pause;
            }
            state.off_network = offline;
        }
        Started => step.event = Some("started".into()),
        Published => state.phase = HostStage::Up,
        Stopping if input.running => step.event = Some("paused".into()),
        Stopping => {}
        Stop => state.phase = HostStage::Off,
        Failed => {
            state.phase = HostStage::Failed;
            step.delay = hosting_retry_after(input.seat, input.missing_pass);
        }
        Away if input.phone => {
            state.background = input.away == Some(true);
            step.action = hosting_background(state.background, input.running, input.starting, input.enabled);
            if step.action == HostingAction::PauseLater {
                step.delay = Some(TIMINGS.away);
            }
        }
        Away => {}
        Network => {
            step.action = network(HostObservation {
                configured: input.wifi_only.is_some(),
                phone: input.phone,
                wifi_only: input.wifi_only.unwrap_or(false),
                on: input.enabled,
                background: state.background,
                running: input.running,
                away: state.off_network,
                online: input.online,
            });
            match step.action {
                HostingAction::StopWatching if input.online.is_none() => state.off_network = false,
                HostingAction::Pause => {
                    state.off_network = true;
                    step.event = Some("offNetwork".into());
                }
                HostingAction::Start => {
                    state.off_network = false;
                    step.event = Some("backOnNetwork".into());
                }
                _ => {}
            }
        }
    }
    step
}

pub(super) fn owns(id: Option<&str>, current: Option<&str>) -> bool {
    id.is_some_and(|id| current.and_then(Hosted::read).is_some_and(|address| address.relay == id))
}

fn publish(input: HostPublicationInput) -> HostPublication {
    let id = input.live.or_else(|| super::control::hosting_saved_id(&input.saved));
    let via = hosting_saved_hub(&input.via, &input.fallback);
    let canonical = canonical(&via).unwrap_or_else(|| via.clone());
    let mine = owns(id.as_deref(), input.current.as_deref());
    let write = |relay: &String, node| Hosted { relay: relay.clone(), node, via: Some(canonical.clone()) }.to_string();
    let own = id.as_ref().map(|relay| write(relay, None));
    let direct = id.as_ref().zip(input.node).filter(|_| input.up).map(|(relay, node)| write(relay, Some(node)));
    HostPublication { id, via, canonical, own, direct, mine }
}

fn network(s: HostObservation) -> HostingAction {
    use HostingAction::*;
    if !s.on || !s.configured || !(s.wifi_only || s.phone) {
        return StopWatching;
    }
    match s.online {
        None => CheckAddress,
        Some(_) if s.background => Idle,
        Some(false) if s.running => Pause,
        Some(true) if s.away && !s.running => Start,
        _ => Idle,
    }
}

fn resumed(enabled: bool, running: bool, holding: bool) -> HostMove {
    if enabled && !running {
        HostMove::Start
    } else if running && holding {
        HostMove::CheckSettings
    } else {
        HostMove::Wait
    }
}

fn movement(s: HostPosition) -> HostMove {
    use HostMove::*;
    if s.home {
        if s.away { TakeBack } else { resumed(false, s.running, s.holding) }
    } else if s.running {
        HandOver
    } else if s.starting {
        Wait
    } else {
        match s.at {
            None => ReadTime,
            Some(at) if at != 0 && s.used && s.sent != at.to_string() => SendSettings,
            _ => Wait,
        }
    }
}

fn events(before: HostCounters, after: HostCounters) -> Vec<String> {
    let mut out = Vec::new();
    if after.capped && !before.capped {
        out.push("capReached".into())
    }
    if !before.month.is_empty() && before.month != after.month {
        out.push("monthStarted".into())
    }
    if before.low != after.low {
        out.push(if after.low { "diskLow" } else { "diskOk" }.into())
    }
    out
}

fn remembered(raw: &str, nonce: &str, now: i64) -> Option<String> {
    let mut seen = Json::read(raw).unwrap_or_default().into_map();
    if seen.get(nonce).is_some() {
        return None;
    }
    seen.0.retain(|(_, at)| at.int().is_some_and(|t| t.abs_diff(now) <= 2 * super::manage::WINDOW));
    if seen.0.len() >= super::manage::NONCES {
        seen.0.drain(..seen.0.len() - (super::manage::NONCES - 1));
    }
    seen.set(nonce, now);
    Some(Json::from(seen).to_string())
}

calls! {
    now {
        pub fn hosting_initial()->HostLifecycle {
            HostLifecycle{phase:HostStage::Off,elsewhere:false,other_runs:false,off_network:false,background:false}
        }
        pub fn hosting_advance(state:HostLifecycle,input:HostObservationStep)->HostTransition{advance(state,input)}
        pub fn hosting_access(power:&str,configured:bool,phone:bool,side:Option<&str>,home:Option<&str>)->HostAccess{
            let enabled=super::control::hosting_enabled(super::control::HostSetting::Power,power);
            HostAccess{enabled,set_up:configured||enabled,may_hand_over:!phone&&side==Some("app"),clear_shared:side.is_none()||home==side}
        }
        pub fn hosting_publication(input:HostPublicationInput)->HostPublication {publish(input)}
        pub fn hosting_readings(before:HostCounters,after:HostCounters,rooms:Vec<HostRoomReading>)->HostReadings {
            use super::control::HostBytes;
            let mut disk=vec![];
            let mut traffic=vec![];
            for r in rooms {
                if r.disk>0 {disk.push(HostBytes{key:r.key.clone(),bytes:r.disk})}
                let bytes=r.up.wrapping_add(r.down);
                if bytes>0 {traffic.push(HostBytes{key:r.key,bytes})}
            }
            HostReadings{disk,traffic,events:events(before,after.clone()),counters:after}
        }
        pub fn hosting_timings()->HostTimings {TIMINGS}
        pub fn hosting_defaults()->HostDefaults {DEFAULTS}
        pub fn hosting_moved_keys()->Vec<String>{
            ["relay_host_lan","relay_host_port","relay_host_via","relay_host_helpers","relay_host_id"].into_iter().map(String::from).collect()
        }
        /// A failed start can recover automatically from an incoming transfer only on a shared seat.
        pub fn hosting_retry_after(seat:bool,pass_unavailable:bool)->Option<i64>{
            (seat && pass_unavailable).then_some(TIMINGS.look)
        }
        /// Re-sample the hub and lock after notifying listeners that the relay has moved back.
        pub fn hosting_resumed(enabled:bool,running:bool,holding:bool)->HostMove {resumed(enabled,running,holding)}
        /// Opening the channel can synchronously change the node. Ask again after opening it.
        pub fn hosting_channel(wanted:bool,open:bool,on:bool,upping:bool)->HostChannel {
            use HostChannel::*;
            match (wanted,open) {
                (true,false)=>Open,
                (false,true)=>Close,
                (true,true) if on && !upping=>CheckNode,
                _=>Idle,
            }
        }
        pub fn hosting_can_forward(open:bool,running:bool,on:bool,helpers_only:bool,direct_when_down:bool)->bool {
            open && running && on && !helpers_only && direct_when_down
        }
        pub fn hosting_port_taken(error:Option<i64>)->bool {matches!(error, Some(48|98|10048))}
        pub fn hosting_port(port:i64)->bool {(1024..=65535).contains(&port)}
        pub fn hosting_hub(typed:&str,default_via:&str,plain:bool)->Option<String>{
            let url=tidy(typed)?;
            let allowed = url.is_empty() || url.starts_with("wss://") || plain && url.starts_with("ws://");
            if is_ghost_relay(&url) || !allowed { return None; }
            Some(if url==default_via{String::new()}else{url})
        }
        pub fn hosting_saved_hub(text:&str,default_via:&str)->String{
            canonical(text).filter(|s|s.ends_with("/hub")).unwrap_or_else(||default_via.to_owned())
        }
        pub fn hosting_move(state:HostPosition)->HostMove{movement(state)}
        pub fn hosting_background(away:bool,running:bool,starting:bool,on:bool)->HostingAction{
            use HostingAction::*;
            if away && (running||starting){PauseLater}else if !away && on && !running{Start}else{Idle}
        }
        pub fn hosting_seen(raw:&str,nonce:&str,now:i64)->Option<String>{remembered(raw,nonce,now)}
        pub fn hosting_device_name(name:&str)->String{units::start(units::trim(name),60)}
        pub fn hosting_known(raw:&str)->Vec<String>{super::kept::chosen(raw).into_iter().filter(|s|units::length(s)==64).collect()}
        pub fn hosting_select(raw:&str,room:&str,on:bool)->Option<HostChoiceChange>{
            let mut all=super::kept::chosen(raw);
            all.retain(|s|units::length(s)==64);
            if all.iter().any(|s|s==room)==on{return None}
            if on {all.push(room.to_owned());}else{all.retain(|s|s!=room);}
            all.sort_by(|a,b|units::order(a,b));
            let value=Json::from(all).to_string();
            let event=if on {"circleOn"} else {"circleOff"};
            Some(HostChoiceChange{value,event:event.into()})
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recorded_runtime_transitions_and_retry_delays() {
        let data = Json::read(include_str!("../../vectors/host_lifecycle_v1.json")).unwrap();
        let mut state = hosting_initial();
        for row in data.get("lifecycle").unwrap().list().unwrap() {
            let r = row.list().unwrap();
            let flag = r[1].bool();
            let input = HostObservationStep {
                signal: HostSignal::named(r[0].str().unwrap()).unwrap(),
                home: flag,
                runner: flag,
                online: flag,
                away: flag,
                seat: true,
                missing_pass: flag == Some(true),
                phone: true,
                enabled: true,
                running: state.phase == HostStage::Up,
                starting: state.phase == HostStage::Starting,
                wifi_only: Some(false),
            };
            let step = hosting_advance(state, input);
            state = step.state;
            assert_eq!(Some(state.phase), HostStage::named(r[2].str().unwrap()));
            assert_eq!(crate::json!([state.elsewhere, state.off_network, state.background, step.delay, step.event]), Json::List(r[3..].to_vec()),);
        }
    }

    #[test]
    fn transfer_keeps_only_relay_choices_at_application_time() {
        use super::super::kept::{hosting_give, hosting_receive};
        let data = Json::read(include_str!("../../vectors/host_lifecycle_v1.json")).unwrap();
        let choices = data.get("choices").unwrap().list().unwrap();
        let text = choices[0].to_string();
        let sent = hosting_give("app", 42, &text, None).unwrap();
        assert_eq!(hosting_receive(&sent, "window", false).unwrap().settings, text);
        assert_eq!(hosting_receive(&sent, "window", true).unwrap().settings, choices[1].str().unwrap());
        assert!(!hosting_receive(&sent, "app", true).unwrap().mine);
    }

    #[test]
    fn opening_a_locked_relay_waits_and_other_running_changes_are_notified_once() {
        let mut input = HostObservationStep {
            signal: HostSignal::Seat,
            home: Some(true),
            runner: None,
            online: None,
            away: None,
            seat: true,
            missing_pass: false,
            phone: false,
            enabled: true,
            running: false,
            starting: true,
            wifi_only: None,
        };
        let step = hosting_advance(hosting_initial(), input.clone());
        assert_eq!(step.wait, Some(15_000));
        input.signal = HostSignal::Runner;
        input.runner = Some(true);
        let step = hosting_advance(step.state, input.clone());
        assert!(step.notify);
        assert!(!hosting_advance(step.state, input).notify);
    }

    #[test]
    fn only_the_home_side_can_clear_a_shared_pass() {
        let data = Json::read(include_str!("../../vectors/host_lifecycle_v1.json")).unwrap();
        for row in data.get("access").unwrap().list().unwrap() {
            let r = row.list().unwrap();
            let power = if r[0].bool() == Some(true) { "on" } else { "" };
            let access = hosting_access(power, r[1].bool().unwrap(), r[2].bool().unwrap(), r[3].str(), r[4].str());
            assert_eq!(crate::json!([access.enabled, access.set_up, access.may_hand_over, access.clear_shared]), Json::List(r[5..].to_vec()));
        }
    }

    #[test]
    fn network_replies_do_not_restart_an_app_in_background() {
        let make = |bg, on| HostObservation {
            configured: true,
            phone: true,
            wifi_only: false,
            on,
            background: bg,
            running: false,
            away: true,
            online: Some(true),
        };
        assert!(matches!(network(make(true, true)), HostingAction::Idle));
        assert!(matches!(network(make(false, false)), HostingAction::StopWatching));
        assert!(matches!(network(make(false, true)), HostingAction::Start));
    }
    #[test]
    fn a_move_is_given_only_once_even_when_the_receiver_is_stopped() {
        let make = |sent: &str| HostPosition {
            home: false,
            running: false,
            starting: false,
            away: true,
            holding: false,
            used: true,
            at: Some(10),
            sent: sent.into(),
        };
        assert!(matches!(movement(make("9")), HostMove::SendSettings));
        assert!(matches!(movement(make("10")), HostMove::Wait));
    }
    #[test]
    fn repeat_requests_do_not_spend_another_try() {
        let kept = remembered("{}", "A", 20).unwrap();
        assert!(remembered(&kept, "A", 20).is_none());
        let kept = remembered(&kept, "B", 600_021).unwrap();
        assert_eq!(kept, r#"{"B":600021}"#);
    }
}
