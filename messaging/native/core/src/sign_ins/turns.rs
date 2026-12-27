//! The switches and the sign-ins kept the same while the app runs: what is told of them, and what they want done.
//!
//! The app is asked how things stand here before each word to either, and does what takes a while (starting a network, fetching
//! a pack) without an answer being waited for: it says so when it is done.
use super::No;
use super::kept::{self, Network, NetworkOff, NetworkState, SignIn, SignIns};
use super::switches::{self, Here, Switches};
use crate::account::copies::{self, Found, Over};
use crate::account::{KeptNot, Thing};
use crate::json::Json;
use crate::linked::Cookie;
use crate::running::{
    Core, Engine, account_said, network_sign_in, network_start, networks_here, pack_fetch, passcode_ask, phone_ask, plugin_turn, switches_here,
};
use crate::{calls, wire};
use std::mem::take;

wire! {
    /// The host's view of a session. The persisted record is always read and written by SignIn.
    pub struct SessionPacket {
        pub cookies: Vec<Cookie>,
        pub at: i64,
        pub agent: String,
        pub site: String,
        pub others: Vec<String>,
    }

    /// How the plugins stand on this device.
    pub struct SwitchesHere {
        /// The account signed in to; empty for none.
        pub account: String,
        /// Whether the relay tells when the account's record has changed.
        pub told: bool,
        /// All but those in development, which are this device's own.
        pub plugins: Vec<PluginHere>,
    }
    pub struct PluginHere {
        pub id: String,
        pub on: bool,
        /// A network that is signed in to.
        pub signed_in: bool,
        /// A pack's.
        pub version: Option<String>,
        /// The person switched it by hand, or it is a pack or a network that is on.
        pub chosen: bool,
    }
    /// How the networks stand on this device.
    pub struct NetworksHere {
        /// Whether this is a phone, which signs in by itself.
        pub phone: bool,
        /// Whether this is a computer that follows a phone.
        pub follows: bool,
        pub name: String,
        pub told: bool,
        pub networks: Vec<NetworkHere>,
    }
    pub struct NetworkHere {
        pub id: String,
        pub state: NetworkState,
        pub on: bool,
        pub off: NetworkOff,
        /// Whether this build has it, or can fetch what it runs on.
        pub can_connect: bool,
        /// Whether it asks for a passcode besides its cookies.
        pub passcode: bool,
        /// The sign-in it holds, a JSON object.
        pub held: Option<String>,
    }
    /// The last thing the person said of a plugin, here or on another device.
    pub struct PluginSaid {
        pub id: String,
        pub on: bool,
        pub at: i64,
    }
}

/// What an account is signed in to and has switched on, as the app runs. The sign-ins have secrets in them.
#[derive(Default)]
pub struct Elsewhere {
    switches: Option<Switches>,
    sign_ins: Option<SignIns>,
    /// The computers that ask for this phone's sign-ins.
    asked: Vec<u32>,
    links: LinkRefresh,
}

impl Engine for Elsewhere {}

const LINK_CHECK: &str = "elsewhere: linked chats";

fn check_links(core: &mut Core) {
    core.later(LINK_CHECK, super::every(false), check_links);
    crate::running::link_announcements(core, |core, told| {
        if let Some(told) = told
            && core.elsewhere.links.due(told)
        {
            crate::running::read_chat_links(core);
        }
    });
}

/// On an older relay every check is needed. A relay that announces changes needs only
/// an occasional rescan. Older checks do not advance the count of announced ones.
#[derive(Default)]
struct LinkRefresh(u8);

impl LinkRefresh {
    fn due(&mut self, announced: bool) -> bool {
        if !announced {
            return true;
        }
        self.0 = (self.0 + 1) % (super::every(true) / super::every(false)) as u8;
        self.0 == 0
    }
}

const SWITCHES: &str = "elsewhere: switches";
const SIGN_INS: &str = "elsewhere: sign-ins";

/// Tells the switches something, once it is known how they stand here.
fn of_switches(core: &mut Core, tell: impl FnOnce(&mut Switches, i64) + Send + 'static) {
    switches_here(core, move |core, here| {
        let now = core.now;
        let kept = (core.kept(Switches::ON).to_owned(), core.kept(Switches::LIST).to_owned());
        let (Some(switches), Some(here)) = (&mut core.elsewhere.switches, here) else { return };
        if switches.account() != here.account {
            let was = std::mem::replace(switches, Switches::new(&here.account, &kept.0, &kept.1));
            switches.askers = was.askers;
        }
        let plugin = |it: PluginHere| Here { id: it.id, on: it.on, signed_in: it.signed_in, version: it.version, chosen: it.chosen };
        (switches.told, switches.here) = (here.told, here.plugins.into_iter().map(plugin).collect());
        tell(switches, now);
        see_to_switches(core);
    });
}
fn see_to_switches(core: &mut Core) {
    let now = core.now;
    let Some(switches) = &mut core.elsewhere.switches else { return };
    let (todo, wake) = (switches.todo(), switches.wake());
    let rested = if switches.rests() { take(&mut switches.askers) } else { vec![] };
    for one in todo {
        match one {
            switches::Do::Read => copies::read(core, Thing::Blob, |core, found| {
                let record = record(found);
                of_switches(core, move |switches, now| switches.read(record, now));
            }),
            switches::Do::Write(record) => copies::write(core, Thing::Blob, record.into_map(), Over::Read, |core, went| {
                of_switches(core, move |switches, now| switches.written(written(went), now));
            }),
            switches::Do::Turn(id, on) => plugin_turn(core, &id, on),
            switches::Do::Fetch(id, version) => pack_fetch(core, &id, version.as_deref()),
            switches::Do::Keep(name, word) => core.keep(name, word),
        }
    }
    wake_for(core, SWITCHES, wake.map(|at| at - now), |core| of_switches(core, Switches::tick));
    rested.into_iter().for_each(|work| account_said(core, work, None, None));
}

/// Tells the sign-ins something, once it is known how the networks stand here.
fn of_sign_ins(core: &mut Core, tell: impl FnOnce(&mut SignIns, &Switches, i64) + Send + 'static) {
    networks_here(core, move |core, here| {
        let now = core.now;
        let Elsewhere { sign_ins: Some(sign_ins), switches, .. } = &mut *core.elsewhere else { return };
        let Some(here) = here else { return };
        (sign_ins.phone, sign_ins.follows, sign_ins.told, sign_ins.name) = (here.phone, here.follows, here.told, here.name);
        let network = |it: NetworkHere| Network {
            held: it.held.and_then(|held| SignIn::read(&Json::read(&held)?)),
            id: it.id,
            state: it.state,
            on: it.on,
            off: it.off,
            can_connect: it.can_connect,
            passcode: it.passcode,
        };
        sign_ins.networks = here.networks.into_iter().map(network).collect();
        tell(sign_ins, switches.as_ref().unwrap_or(&Switches::default()), now);
        see_to_sign_ins(core);
    });
}
fn see_to_sign_ins(core: &mut Core) {
    let now = core.now;
    let Some(sign_ins) = &mut core.elsewhere.sign_ins else { return };
    let (todo, wake) = (sign_ins.todo(), sign_ins.wake());
    let rested = if sign_ins.rests() { take(&mut sign_ins.askers) } else { vec![] };
    for one in todo {
        match one {
            kept::Do::Read => copies::read(core, Thing::Blob, |core, found| {
                let record = record(found);
                of_sign_ins(core, move |sign_ins, switches, now| sign_ins.read(record, switches, now));
            }),
            kept::Do::Write(record) => copies::write(core, Thing::Blob, record.into_map(), Over::Read, |core, went| {
                of_sign_ins(core, move |sign_ins, _, now| sign_ins.written(written(went), now));
            }),
            kept::Do::AskPhone(held) => phone_ask(core, &held.to_string(), |core, said| {
                let said = said.flatten().and_then(|said| Json::read(&said));
                of_sign_ins(core, move |sign_ins, switches, now| sign_ins.phone_said(said.as_ref(), switches, now));
            }),
            kept::Do::Answer(answer) => {
                let answer = answer.to_string();
                take(&mut core.elsewhere.asked).into_iter().for_each(|work| account_said(core, work, Some(&answer), None));
            }
            kept::Do::SwitchOn(id) => network_start(core, &id),
            kept::Do::AskPasscode(id) => passcode_ask(core, &id),
            kept::Do::SignIn(id, one) => network_sign_in(core, &id, &Json::from(one.json(None)).to_string()),
            kept::Do::Keep(name, word) => core.keep(&name, word),
        }
    }
    wake_for(core, SIGN_INS, wake.map(|at| at - now), |core| of_sign_ins(core, |sign_ins, _, now| sign_ins.tick(now)));
    rested.into_iter().for_each(|work| account_said(core, work, None, None));
}

fn wake_for(core: &mut Core, name: &'static str, ms: Option<i64>, then: fn(&mut Core)) {
    match ms {
        Some(ms) => core.later(name, ms.max(0), then),
        None => core.not_later(name),
    }
}
fn record(found: Result<Found, KeptNot>) -> Result<Option<Json>, No> {
    found.map(|found| found.whole.map(Json::from)).map_err(|_| No::Away)
}
fn written(went: Result<(), KeptNot>) -> Result<(), No> {
    went.map_err(|not| if not == KeptNot::Conflict { No::Changed } else { No::Away })
}

calls! {
    now {
        pub fn sign_in_unpack(text: &str) -> Option<SessionPacket> {
            let sign = SignIn::read(&Json::read(text)?)?;
            Some(SessionPacket {
                cookies: sign.cookies.into_iter().map(|(name, value)| Cookie { name, value }).collect(),
                at: sign.at, agent: sign.agent, site: sign.site,
                others: sign.others.iter().map(|one| Json::from(one.json(None)).to_string()).collect(),
            })
        }
        pub fn sign_in_pack(packet: SessionPacket, from: Option<&str>) -> String {
            let sign = SignIn {
                cookies: packet.cookies.into_iter().map(|c| (c.name, c.value)).collect(),
                at: packet.at, agent: packet.agent, site: packet.site,
                others: packet.others.iter().filter_map(|text| SignIn::read(&Json::read(text)?)).collect(),
            };
            Json::from(sign.json(from)).to_string()
        }

        pub fn sign_in_switch(value: &str, by: &str) -> NetworkOff {
            match (value, by) {
                ("off", "hand") => NetworkOff::ByHand,
                ("off", _) => NetworkOff::Settled,
                _ => NetworkOff::No,
            }
        }
        /// Recheck at dispatch and after enabling. A different sign-in may have
        /// already brought up the helper before the device handles SwitchOn.
        pub fn network_start_wait(state: NetworkState) -> Option<i64> {
            network_listener_wait(state == NetworkState::Unavailable)
        }
        /// The host can release its startup listener when the sign-in stops waiting.
        pub fn network_listener_wait(unavailable: bool) -> Option<i64> {
            unavailable.then_some(kept::COMING_UP)
        }
    }
    turn {
        pub fn links_started(core: &mut Core) {
            core.elsewhere.links = LinkRefresh::default();
            core.later(LINK_CHECK, super::every(false), check_links);
        }
        /// Which plugins are on is the same on every device of the account from now on, where the person has not switched that
        /// off.
        pub fn switches_begin(core: &mut Core) {
            let (on, list) = (core.kept(Switches::ON).to_owned(), core.kept(Switches::LIST).to_owned());
            let kept = Json::read(&list).unwrap_or(Json::Null);
            core.elsewhere.switches = Some(Switches::new(kept.get("account").and_then(Json::str).unwrap_or_default(), &on, &list));
            of_switches(core, |_, _| {});
        }
        /// Brings this device and the account's others into step now; `account_said` once that is done.
        pub fn switches_sync(core: &mut Core, work: u32) {
            if core.elsewhere.switches.is_none() {
                return account_said(core, work, None, None);
            }
            of_switches(core, move |switches, now| {
                switches.askers.push(work);
                switches.sync(now);
            });
        }
        /// The app came to the front.
        pub fn switches_front(core: &mut Core) {
            of_switches(core, |switches, now| switches.front(now));
        }
        /// The person switched a plugin, at its version where it is a pack.
        pub fn plugin_switched(core: &mut Core, id: &str, on: bool, version: Option<&str>) {
            let (id, version) = (id.to_owned(), version.map(str::to_owned));
            of_switches(core, move |switches, now| switches.switched(&id, on, version.as_deref(), now));
        }
        /// The person has them kept the same from now on, or no more.
        pub fn switches_set(core: &mut Core, on: bool) {
            of_switches(core, move |switches, now| switches.set_on(on, now));
        }
        /// What one waited for may be there now, as the marketplace's list of packs.
        pub fn switches_look_again(core: &mut Core) {
            of_switches(core, |switches, now| switches.look_again(now));
        }
        /// What was asked of a plugin with `plugin_turn` or `pack_fetch` is `done`, or to be tried again later.
        pub fn plugin_done(core: &mut Core, id: &str, done: bool) {
            let id = id.to_owned();
            of_switches(core, move |switches, now| switches.done(&id, done, now));
        }

        /// The account's sign-ins to other networks are the same on every device from now on.
        pub fn sign_ins_begin(core: &mut Core) {
            let kept: Vec<_> = core.kept_under("curl_").map(|(name, word)| (name.to_owned(), word.to_owned())).collect();
            core.elsewhere.sign_ins = Some(SignIns::new(kept));
        }
        pub fn sign_ins_end(core: &mut Core) {
            core.elsewhere.sign_ins = None;
            core.not_later(SIGN_INS);
        }
        /// Brings this device and the account's others into step now; `account_said` once that is done.
        pub fn sign_ins_pull(core: &mut Core, work: u32) {
            if core.elsewhere.sign_ins.is_none() {
                return account_said(core, work, None, None);
            }
            of_sign_ins(core, move |sign_ins, _, now| {
                sign_ins.askers.push(work);
                sign_ins.pull(now);
            });
        }
        /// The person signed in to a network here, with `made` where the network can't say with what: a JSON object.
        pub fn sign_in_share(core: &mut Core, id: &str, made: &str) {
            let (id, made) = (id.to_owned(), Json::read(made).as_ref().and_then(SignIn::read));
            of_sign_ins(core, move |sign_ins, _, now| {
                if let Some(network) = sign_ins.networks.iter_mut().find(|it| it.id == id && it.held.is_none()) {
                    network.held = made;
                }
                sign_ins.share(&id, now);
            });
        }
        /// The person signed out of a network here.
        pub fn sign_in_unshare(core: &mut Core, id: &str) {
            let id = id.to_owned();
            of_sign_ins(core, move |sign_ins, _, now| sign_ins.unshare(&id, now));
        }
        /// The person signed in with `one`, a sign-in that the account keeps.
        pub fn sign_in_took(core: &mut Core, id: &str, one: &str) {
            let one = Json::read(one).as_ref().and_then(SignIn::read);
            if let (Some(one), Some(sign_ins)) = (one, &mut core.elsewhere.sign_ins) {
                sign_ins.took(id, &one);
                see_to_sign_ins(core);
            }
        }
        /// The sign-in that the account keeps for a network, a JSON object.
        pub fn sign_in_kept(core: &mut Core, work: u32, id: &str) {
            let id = id.to_owned();
            copies::read(core, Thing::Blob, move |core, found| {
                let one = found.ok().and_then(|found| kept::entry(found.whole?.into(), &id));
                account_said(core, work, one.map(|one| Json::from(one.json(None)).to_string()).as_deref(), None);
            });
        }
        /// On a phone: a computer that follows it asks for the sign-ins here, and says which it has itself. `account_said` has
        /// the answer.
        pub fn sign_ins_asked(core: &mut Core, work: u32, question: &str) {
            if core.elsewhere.sign_ins.is_none() {
                return account_said(core, work, Some(r#"{"entries":{}}"#), None);
            }
            let question = Json::read(question).unwrap_or(Json::Null);
            core.elsewhere.asked.push(work);
            of_sign_ins(core, move |sign_ins, switches, now| sign_ins.asked(&question, switches, now));
        }
        /// The network that was to be started was, or can't be.
        pub fn network_started(core: &mut Core, id: &str) {
            let id = id.to_owned();
            of_sign_ins(core, move |sign_ins, _, now| sign_ins.started(&id, now));
        }
        /// How the networks stand has changed.
        pub fn networks_changed(core: &mut Core) {
            of_sign_ins(core, |sign_ins, _, now| sign_ins.changed(now));
        }
        /// The network was signed in to with what `network_sign_in` gave, or was not.
        pub fn network_signed_in(core: &mut Core, id: &str, went: bool) {
            let id = id.to_owned();
            of_sign_ins(core, move |sign_ins, _, now| sign_ins.signed_in(&id, went, now));
        }
    }
    watch {
        /// What the person last said of each plugin.
        pub fn plugins_said(core: &Core) -> Vec<PluginSaid> {
            let lines = core.elsewhere.switches.as_ref().map(Switches::lines).unwrap_or_default();
            lines.iter().map(|(id, line)| PluginSaid { id: id.clone(), on: line.on, at: line.at }).collect()
        }
    }
}

#[cfg(test)]
mod link_tests {
    use super::*;

    #[test]
    fn desktop_cadence_and_choices_match_curl_sync() {
        let mut links = LinkRefresh::default();
        let flags = [true, true, false, true, false, true, true, true, true, true, true, true, false, false, true];
        let observed: String = flags.into_iter().map(|told| if links.due(told) { '1' } else { '0' }).collect();
        assert_eq!(observed, "001010100001110");
        let switches = ["on", "", "off"].map(|value| ["", "hand", "other"].map(|by| sign_in_switch(value, by)));
        use NetworkOff::*;
        assert_eq!(switches, [[No; 3], [No; 3], [Settled, ByHand, Settled]]);
        assert_eq!(super::super::every(false), 120_000);
        assert_eq!(network_start_wait(NetworkState::Unavailable), Some(10_000));
        for state in [NetworkState::Ready, NetworkState::SigningIn, NetworkState::SignedOut] {
            assert!(network_start_wait(state).is_none());
        }
        assert_eq!(network_listener_wait(true), Some(10_000));
        assert_eq!(network_listener_wait(false), None);
    }
}

#[cfg(test)]
mod packet_tests {
    use super::*;

    #[test]
    fn reads_legacy_sessions_and_writes_origin_only_on_the_primary_record() {
        let raw = r#"{"cookies":{"a":"b"},"at":1,"others":[null,{"cookies":{"w":"z"},"site":"work"}]}"#;
        let packet = sign_in_unpack(raw).unwrap();
        assert_eq!(packet.others.len(), 1);
        let output = sign_in_pack(packet, Some("Mac"));
        assert_eq!(output, r#"{"cookies":{"a":"b"},"at":1,"from":"Mac","others":[{"cookies":{"w":"z"},"site":"work"}]}"#);
        assert!(sign_in_unpack(r#"{"cookies":{}}"#).is_none());
        assert!(sign_in_unpack(r#"{"gone":42}"#).is_none());
    }
}
