//! One device opening its records, then its connections. The same beginning is replayed after a failed turn.
pub mod actions;
pub mod audio;
pub mod browser;
mod choices;
mod handover;
pub mod host;
#[cfg(test)]
mod tests;
pub mod window;

use crate::calls::Refusal;
use crate::friends::outside::Routes;
use crate::net::board::RouteIs;
use crate::net::links::{self, LinkAbout};
use crate::net::{fallback, homes, moves, own, using};
use crate::open_chat::later;
use crate::packets::{digits, prekeys::SECRETS};
use crate::people::outside::AccountKey;
use crate::running::{self, Core, Engine};
use crate::spaces::room;
use crate::time::SECOND;
use crate::{assistant, calls, chats, circles, friends, names, net, people, rail, wire};
pub use choices::CALLS as CHOICES;
pub(crate) use choices::installation;
pub use handover::CALLS as HANDOVER;

pub(crate) const COMPUTER_LOOK: i64 = 10 * SECOND;

names! {
    pub enum StartOn { Phone, Computer, Page }
    pub enum Footing { Nobody, Waiting, SignedIn, Unreadable, Elsewhere }
    pub enum TabStep { StopRoutes, WritePrefs, Flush, Close, Finished }
    pub enum StartService { OwnMove, Routes, Friends, CheckRelay, Groups, Voice, Circles, Strangers, Offers }
    pub enum WakeLink { Down, Connecting, Up, Absent }
}

wire! {
    /// What to read from the system key store. A late answer cannot belong to another start.
    pub struct StartRead {
        pub number: u32,
        pub name: String,
    }
    /// The device's conversations. A page supplies its blocks with what it kept.
    pub struct StartChats<'a> {
        pub file: Option<&'a str>,
        pub old_form: Option<&'a str>,
        pub base: i64,
        pub record: Option<&'a [u8]>,
        pub record_file: Option<&'a str>,
        pub again: bool,
        pub blocks: bool,
    }
    /// The device already has an identity. The signing key stays with its host.
    pub struct StartNetwork<'a> {
        pub hub: LinkAbout<'a>,
        pub buddies: &'a str,
        pub peers: Vec<net::NetKey<'a>>,
        pub routes: Vec<RouteIs<'a>>,
        pub off: Vec<String>,
        pub numbers: bool,
        pub quantum: bool,
        pub wanted: bool,
        pub device_id: Option<String>,
    }
    pub struct StartDevice<'a> {
        pub on: StartOn,
        pub linked: bool,
        pub adopted: bool,
        pub taken: bool,
        /// A host with no carriers, including a replay of a kept record.
        pub offline: bool,
        pub chats: Option<StartChats<'a>>,
        pub network: Option<StartNetwork<'a>>,
    }
    /// Inputs and result of a look at a computer's clock. A second dial waits for the one under way.
    pub struct WakeClock {
        pub last: i64,
        pub slept: Option<i64>,
        pub looks: u32,
        pub resume: Option<i64>,
    }
}

#[derive(Default)]
pub struct Start {
    status: Option<Footing>,
    on: Option<StartOn>,
    tab: Option<TabStep>,
    hub: Option<u32>,
    away: Option<i64>,
    number: u32,
    reading: Option<StartRead>,
    after: Option<After>,
    clock: Option<WakeClock>,
}

type After = Box<dyn FnOnce(&mut Core, Option<String>) + Send>;

impl Engine for Start {}

pub fn account_changed(core: &mut Core) {
    cancel_reads(core);
    if let Some(link) = core.start.hub.take() {
        links::link_stop(core, link);
        own::own_begin(core, None, &[], "", None);
        core.start.status = Some(Footing::Nobody);
    }
}

wire! {

    pub struct StartupHost { pub on: StartOn, pub linked: bool, pub adopted: bool }

}

calls! {
    now {

        pub fn startup_host(web:bool, desktop:bool, paired:bool, texts:bool, own:bool) -> StartupHost {
            let on=if web {StartOn::Page} else if desktop {StartOn::Computer} else {StartOn::Phone};
            StartupHost { on, linked:paired || texts, adopted:paired && own }
        }

        /// Services whose hosts must finish attaching before the next one can start.
        pub fn start_services(adopted: bool) -> Vec<StartService> {
            use StartService::*;
            if adopted {
                vec![OwnMove, Routes, Friends, CheckRelay, Strangers]
            } else {
                vec![OwnMove, Routes, Friends, CheckRelay, Groups, Voice, Circles, Strangers, Offers]
            }
        }
        /// A look at the clock after a computer might have slept.
        pub fn wake_look(previous: Option<WakeClock>, now: i64, every: i64, link: WakeLink) -> WakeClock {
            let mut next = previous.unwrap_or(WakeClock { last: now, slept: None, looks: 0, resume: None });
            let gap = now.saturating_sub(next.last);
            next.last = now;
            next.resume = None;
            if gap > every.saturating_add(45 * SECOND) {
                next.slept = Some(gap);
                next.looks = 6;
            } else if next.looks > 0 {
                next.looks -= 1;
            } else if next.slept.is_none() {
                return next;
            }
            if link != WakeLink::Connecting {
                next.resume = next.slept.take().or_else(|| (link == WakeLink::Down).then_some(0));
            }
            next
        }
        /// Forced takeover must close without writing. A willing tab stops all input before the last write.
        pub fn tab_next(done: Option<TabStep>, forced: bool) -> TabStep {
            use TabStep::*;
            match done {
                Some(Close | Finished) => Finished,
                _ if forced => Close,
                None => StopRoutes,
                Some(StopRoutes) => WritePrefs,
                Some(WritePrefs) => Flush,
                Some(Flush) => Close,
            }
        }
    }
    turn {
        /// Begins after the host supplied the kept names. A full disk leaves this device unopened.
        pub fn start(core: &mut Core, device: StartDevice) -> Result<chats::ChatsBegun, Refusal> {
            if core.start.status.is_some() { return Err(Refusal("already_started".into())); }
            *core.start = Start { on: Some(device.on), ..Start::default() };
            if device.taken {
                core.start.status = Some(Footing::Elsewhere);
                return Ok(chats::ChatsBegun { read:true, needs:None });
            }
            let alone = choices::computer_alone(device.linked, device.adopted, !core.kept("me_username").is_empty());
            let waiting = device.on == StartOn::Computer && !alone && !device.adopted;
            core.start.status = Some(Footing::Unreadable);
            rail::rail_begin(core);
            using::relays_begin(core, device.on != StartOn::Page && !device.offline);
            if !device.offline { fallback::fallback_begin(core); }
            moves::moves_begin(core);
            let read = if let Some(store) = device.chats { start_chats(core,store)? } else { chats::ChatsBegun { read:true, needs:None } };
            if read.needs.is_some() { return Ok(read); }
            later::later_begin(core);
            if waiting {
                core.start.status = Some(Footing::Waiting);
            } else if let Some(network) = device.network.filter(|_| !device.offline) {
                begin_network(core,network,device.adopted)?;
            } else {
                core.start.status = Some(Footing::Nobody);
            }
            Ok(read)
        }
        /// Reopening a profile replaces its conversations and the rooms in the same database.
        pub fn start_chats(core: &mut Core, store: StartChats) -> Result<chats::ChatsBegun, Refusal> {
            let read = chats::chats_begin(core,store.file,store.old_form,store.base,store.record,store.record_file,store.again)?;
            if read.needs.is_some() { return Ok(read); }
            room::rooms_begin(core,store.file)?;
            if store.file.is_none() && store.blocks { assistant::assistants_store(core); }
            Ok(read)
        }
        /// Empty for an absent secret, none when the store cannot answer.
        pub fn start_read_back(core: &mut Core, number: u32, value: Option<String>) {
            if core.start.reading.as_ref().is_none_or(|read|read.number!=number) { return; }
            core.not_later(READ);
            core.start.reading = None;
            if let Some(after) = core.start.after.take() { after(core,value); }
        }
        /// The app left the screen.
        pub fn away(core: &mut Core) {
            if core.start.tab.is_some() { return; }
            core.start.away.get_or_insert(core.now);
            if let Some(link) = core.start.hub {
                net::net_save(core);
                links::link_away(core,link,true);
            }
        }
        /// The app is in front again. The host may know a longer interval than the core saw.
        pub fn seen(core: &mut Core, away_ms: i64) {
            let gap = core.start.away.take().map_or(0,|at| core.now.saturating_sub(at));
            if let Some(link) = core.start.hub.or(core.net.homes.link()) {
                links::link_away(core,link,false);
                links::link_nudge(core,link,gap.max(away_ms));
            }
        }
        /// The app was woken for a moment, as by the phone's look or a notification's button, and nobody is in front of it:
        /// its connection is looked at, and friends are still told that it is put away.
        pub fn woken(core: &mut Core, away_ms: i64) {
            if let Some(link) = core.start.hub.or(core.net.homes.link()) { links::link_nudge(core,link,away_ms); }
        }
        pub fn network_changed(core: &mut Core) {
            if let Some(link) = core.start.hub.or(core.net.homes.link()) { links::link_dial_again(core, link); }
        }
        /// A computer's periodic look, or the window being shown.
        pub fn computer_awake(core: &mut Core, link: WakeLink) -> Option<i64> {
            let clock = wake_look(core.start.clock.take(), core.now, COMPUTER_LOOK, link);
            let slept = clock.resume;
            core.start.clock = Some(clock);
            if let Some(ms) = slept { seen(core, ms); }
            slept
        }
        /// A tab reports each completed step. It stops accepting new work before yielding the profile.
        pub fn tab_hand_over(core: &mut Core, forced: bool) -> TabStep {
            if core.start.on != Some(StartOn::Page) { return TabStep::Finished; }
            if core.start.tab.is_none() {
                cancel_reads(core);
                core.start.status = Some(Footing::Elsewhere);
                if let Some(link) = core.start.hub.take() { links::link_stop(core,link); }
            }
            let step = tab_next(core.start.tab, forced);
            core.start.tab = Some(step);
            step
        }
    }
    watch {
        /// What the host should read next, if anything.
        pub fn start_read(core: &Core) -> Option<StartRead> { core.start.reading.clone() }
        /// Whether this device is ready for its account.
        pub fn footing(core: &Core) -> Footing {
            match core.start.status.unwrap_or(Footing::Nobody) {
                Footing::Nobody | Footing::SignedIn if !core.me.is_empty() => Footing::SignedIn,
                Footing::SignedIn => Footing::Nobody,
                other => other,
            }
        }
    }
}

const RETRY: &str = "start: secrets";

fn begin_network(core: &mut Core, network: StartNetwork, adopted: bool) -> Result<(), Refusal> {
    let StartNetwork { hub, buddies, peers, routes, off, numbers, quantum, wanted, device_id } = network;
    let (link, me, key, device) = (hub.link, hub.id, hub.key, hub.device);
    if digits::<16>(me).is_none() || digits::<16>(device).is_none() || crate::crypto::name_of(key).as_deref() != Some(me) {
        return Err(Refusal("identity".into()));
    }
    let relay = hub.url.to_owned();
    let hub_off = off.iter().any(|it| it == "hub");
    let others = peers.iter().any(|it| it.who != me);
    let dial = !hub_off && choices::routes_start(matches!(core.kept("net_on"), "" | "on"), others, wanted, hub_off) != choices::RouteStart::None;
    running::signed_in(core, me);
    people::people_begin(core, AccountKey { id: me.into(), key: crate::text::base64::encode(key) }, buddies);
    links::link_make(core, hub);
    homes::homes_begin(core, me, key, None);
    homes::homes_at(core, Some(link));
    let replaced = choices::replaced_device(core.kept("hub_device_was"));
    net::net_begin(core, me, device, replaced.as_ref().map(|it| it.device.as_str()), replaced.as_ref().map_or(0, |it| it.at));
    net::net_post_quantum(core, quantum);
    let mine = peers.iter().find(|it| it.who == me).and_then(|it| it.key);
    net::net_keys(core, true, peers);
    let order = routes.iter().map(|it| it.id.into()).collect();
    for route in routes {
        net::route_is(core, route);
    }
    net::routes_are(core, order, off);
    own::own_begin(core, Some(link), mine.unwrap_or_default(), device, None);
    core.start.hub = Some(link);
    let device = device.to_owned();
    read(core, SECRETS, move |core, said| {
        unlock(core, said);
        if dial {
            links::link_start(core, link);
        }
        friends::friends_begin(core, numbers, Routes { up: false, relay, device: device_id });
        if !adopted {
            friends::groups::groups_begin(core);
            read(core, "circle_keys", move |core, keys| {
                circles::circles_begin(core, keys.as_deref(), &device, quantum);
                core.start.status = Some(Footing::SignedIn);
            });
        } else {
            core.start.status = Some(Footing::SignedIn);
        }
    });
    core.start.status = Some(Footing::Waiting);
    Ok(())
}

const READ: &str = "start: read";

fn cancel_reads(core: &mut Core) {
    core.start.reading = None;
    core.start.after = None;
    core.not_later(RETRY);
    core.not_later(READ);
}

fn read(core: &mut Core, name: &str, after: impl FnOnce(&mut Core, Option<String>) + Send + 'static) {
    let number = core.start.number.wrapping_add(1);
    core.start.number = number;
    core.start.reading = Some(StartRead { number, name: name.into() });
    core.start.after = Some(Box::new(after));
    core.later(READ, crate::time::MINUTE, |core| start_read_back(core, core.start.number, None));
}

fn retry(core: &mut Core) {
    if core.start.reading.is_some() {
        core.later(RETRY, 30 * SECOND, retry);
    } else if core.start.hub.is_some() {
        read(core, SECRETS, unlock);
    }
}

fn unlock(core: &mut Core, value: Option<String>) {
    if let Some(value) = value {
        net::net_unlock(core, &value);
    } else {
        core.later(RETRY, 30 * SECOND, retry);
    }
}
