//! A call on another device of this account, including the times when it should be asked again or forgotten.
use super::elsewhere::{Command, Elsewhere, Stands};
use super::names::Channel;
use super::ringing::Came;
use crate::json::Json;
use crate::running::Core;
use crate::{calls, wire};

wire! {
    pub struct RemoteRoute { pub known: Option<bool>, pub probe: bool }
    pub struct RemoteVoice {
        pub channel: Channel,
        pub muted: bool,
        pub deafened: bool,
        pub locked: bool,
        pub volume: i64,
    }
    pub struct RemoteDevice {
        pub device: String,
        pub name: String,
        pub call: RemoteVoice,
        pub heard: i64,
    }
    pub struct RemoteCalls {
        pub devices: Vec<RemoteDevice>,
        pub shown: Option<u32>,
    }
}

calls! {
    now {
        pub fn remote_stale() -> i64 { super::elsewhere::STALE }
        pub fn remote_route(previous: Option<bool>, joined: bool, siblings: bool) -> RemoteRoute {
            RemoteRoute {
                known: (joined || previous.is_some()).then_some(joined),
                probe: joined && previous == Some(false) && siblings,
            }
        }
        pub fn remote_value(number: Option<i64>, on: bool) -> i64 { number.unwrap_or(i64::from(on)) }
    }
    turn {
        /// Starts watching for calls elsewhere. A device that is not watching can still send a command.
        pub fn remote_begin(core: &mut Core, device: &str, name: &str, watch: bool, probe: bool) {
            let mut remote = Elsewhere::new(device, name, core.now);
            if !probe { remote.no_probes(); }
            core.talk.remote = Some(remote);
            core.talk.watches = watch;
            settle(core);
        }
        pub fn remote_end(core: &mut Core) {
            core.talk.remote = None;
            settle(core);
        }
        pub fn remote_here(core: &mut Core, here: Option<RemoteVoice>) {
            let here = here.map(|it| Stands { channel: it.channel, muted: it.muted, deafened: it.deafened, locked: it.locked, volume: it.volume });
            if let Some(it) = &mut core.talk.remote { it.stands(here, core.now); }
            settle(core);
        }
        pub fn remote_back(core: &mut Core) {
            if let Some(it) = &mut core.talk.remote { it.back(); }
            settle(core);
        }
        pub fn remote_heard(core: &mut Core, mine: bool, time: i64, packet: &str) {
            if let (Some(it), Some(body)) = (&mut core.talk.remote, Json::read(packet)) {
                it.received(&Came { from: "", mine, at: time, body: &body }, core.now);
            }
            settle(core);
        }
        pub fn remote_ask(core: &mut Core, device: &str, command: Command, value: i64) {
            if let Some(it) = &mut core.talk.remote { it.ask(device, command, value); }
            settle(core);
        }
        pub fn remote_moved(core: &mut Core, device: &str, room: &str) {
            if let Some(it) = &mut core.talk.remote { it.moved_here(device, room); }
            settle(core);
        }
        pub fn remote_hide(core: &mut Core, device: &str) {
            if let Some(it) = &mut core.talk.remote { it.hide(device); }
            settle(core);
        }
    }
    watch {
        pub fn remote_calls(core: &Core) -> Option<RemoteCalls> {
            let it = core.talk.remote.as_ref()?;
            let devices = it.there.iter().map(|other| {
                let Stands { channel, muted, deafened, locked, volume } = other.is.clone();
                let call = RemoteVoice { channel, muted, deafened, locked, volume };
                RemoteDevice { device: other.device.clone(), name: other.name.clone(), call, heard: other.heard }
            }).collect();
            let shown = it.shown().and_then(|one| it.there.iter().position(|v| v.device == one.device)).map(|i| i as u32);
            Some(RemoteCalls { devices, shown })
        }
    }
}

fn wake(core: &mut Core) {
    if let Some(it) = &mut core.talk.remote {
        it.tick(core.now);
    }
    settle(core);
}

fn settle(core: &mut Core) {
    let watching = core.talk.watches;
    let Some(it) = &mut core.talk.remote else { return core.not_later("remote") };
    let next = it.wake().filter(|_| watching);
    let out = it.todo();
    super::outside::remote(core, out);
    match next {
        Some(time) => core.later("remote", time - core.now, wake),
        None => core.not_later("remote"),
    }
}

#[cfg(test)]
#[test]
fn first_sighting_is_not_a_return_to_the_route() {
    let mut known = None;
    for (joined, siblings, notify) in
        [(false, true, false), (true, true, false), (false, false, false), (true, false, false), (false, false, false), (true, true, true)]
    {
        let step = remote_route(known, joined, siblings);
        known = step.known;
        assert_eq!(step.probe, notify);
    }
}
