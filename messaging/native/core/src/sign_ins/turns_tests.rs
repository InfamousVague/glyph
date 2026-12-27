//! What is switched on and signed in to on one device comes to the other, by cores that run.
use super::kept::{NetworkOff, NetworkState};
use super::turns::*;
use crate::account::copies_tests::{Relay, said};
use crate::json;
use crate::json::{Json, Map};
use crate::running::tests::Device;
use crate::running::{Asked, Core, QUESTIONS};
use crate::wire::{In, Take};
use std::collections::BTreeMap;

struct Here {
    device: Device,
    plugins: BTreeMap<String, bool>,
    phone: bool,
    /// The sign-in of its one network.
    slack: Option<Json>,
    /// The plugins that were switched, and the work that was done, in turn.
    did: Vec<String>,
    ends: Vec<(u32, Option<String>)>,
}

impl Here {
    fn new(phone: bool) -> Self {
        let plugins = BTreeMap::from([("spam".into(), false), ("netslack".into(), false)]);
        let mut it = Self { device: Device::new([]), plugins, phone, slack: None, did: vec![], ends: vec![] };
        it.device.now = 1_790_000_000_000;
        it.device.turn(switches_begin);
        it.device.turn(sign_ins_begin);
        it
    }
    fn turn(&mut self, relay: &mut Relay, does: impl FnOnce(&mut Core)) {
        self.device.turn(does);
        while !self.device.asked.is_empty() {
            for Asked { ticket, question, given } in std::mem::take(&mut self.device.asked) {
                let from = &mut In::new(&given);
                let text = |from: &mut In<'_>| String::take(from).unwrap();
                let answer = match QUESTIONS[question as usize].name {
                    "account_here" => said(&relay.here("one")),
                    "relay_ask" => said(&relay.answer(&Json::read(&text(from)).unwrap())),
                    "switches_here" => said(&self.switches()),
                    "networks_here" => said(&self.networks()),
                    "plugin_turn" => {
                        let (id, on) = (text(from), bool::take(from).unwrap());
                        self.did.push(format!("{id} {on}"));
                        self.plugins.insert(id.clone(), on);
                        self.device.turn(|core| plugin_done(core, &id, true));
                        continue;
                    }
                    "network_sign_in" => {
                        let (id, one) = (text(from), Json::read(&text(from)));
                        self.slack = one;
                        self.device.turn(|core| network_signed_in(core, &id, true));
                        continue;
                    }
                    "account_said" => {
                        let work = u32::take(from).unwrap();
                        self.did.push(format!("work {work}"));
                        self.ends.push((work, <Option<String> as Take>::take(from).unwrap()));
                        continue;
                    }
                    other => panic!("{other}"),
                };
                self.device.answer(ticket, Some(&answer));
            }
        }
    }
    fn wait(&mut self, relay: &mut Relay, ms: i64) {
        let until = self.device.now + ms;
        while let Some(at) = self.device.wake.filter(|at| *at <= until) {
            self.device.now = at;
            self.turn(relay, |_| {});
        }
        self.device.now = until;
    }
    fn switches(&self) -> SwitchesHere {
        let one = |(id, on): (&String, &bool)| PluginHere {
            id: id.clone(),
            on: *on,
            signed_in: id == "netslack" && self.slack.is_some(),
            version: None,
            chosen: false,
        };
        SwitchesHere { account: "one".into(), told: true, plugins: self.plugins.iter().map(one).collect() }
    }
    fn networks(&self) -> NetworksHere {
        let network = NetworkHere {
            id: "slack".into(),
            state: if self.slack.is_some() { NetworkState::Ready } else { NetworkState::SignedOut },
            on: self.plugins["netslack"],
            off: NetworkOff::No,
            can_connect: true,
            passcode: false,
            held: self.slack.as_ref().map(Json::to_string),
        };
        NetworksHere { phone: self.phone, follows: false, name: "Mine".into(), told: true, networks: vec![network] }
    }
}

fn sign_in(token: &str) -> Json {
    json!({"cookies": json!({"token": token}), "ua": "a", "at": 5})
}
fn blob(relay: &Relay) -> Map {
    relay.blob().into_map()
}

#[test]
fn a_switch_and_a_sign_in_come_to_the_other_device() {
    let relay = &mut Relay::default();
    let (mut desk, mut phone) = (Here::new(false), Here::new(true));
    desk.turn(relay, |_| {});
    desk.plugins.insert("spam".into(), true);
    desk.turn(relay, |core| plugin_switched(core, "spam", true, None));
    desk.slack = Some(sign_in("a"));
    desk.plugins.insert("netslack".into(), true);
    desk.turn(relay, |core| plugin_switched(core, "netslack", true, None));
    desk.turn(relay, |core| sign_in_share(core, "slack", ""));
    desk.wait(relay, 3_100);
    let kept = blob(relay);
    assert_eq!(kept.get("plugins").unwrap().get("list").unwrap().members().len(), 2, "both are in the one record");
    assert!(kept.get("entries").unwrap().get("slack").is_some());

    // Asked for before anything else came of it.
    phone.turn(relay, |core| switches_sync(core, 7));
    phone.turn(relay, |core| sign_ins_pull(core, 8));
    assert_eq!(phone.ends, [(7, None), (8, None)]);
    assert_eq!(phone.did, ["spam true", "netslack true", "work 7", "work 8"]);
    assert_eq!(phone.slack.as_ref().and_then(|it| it.get("cookies")).and_then(|it| it.get_str("token")), Some("a"));
    let line = phone.device.turn(|core| plugins_said(core)).into_iter().find(|it| it.id == "spam").unwrap();
    assert!(line.on && line.at >= 1_790_000_000_000);
    // Signed out of on one, the account keeps it no more and the other stays as it is.
    desk.slack = None;
    desk.turn(relay, |core| sign_in_unshare(core, "slack"));
    assert!(blob(relay).get("entries").unwrap().get("slack").unwrap().get("gone").is_some());
    phone.turn(relay, |core| sign_ins_pull(core, 9));
    assert!(phone.slack.is_some());
}

#[test]
fn what_is_asked_for_is_the_accounts_and_nothing_where_it_takes_no_part() {
    let relay = &mut Relay::default();
    let mut phone = Here::new(true);
    phone.slack = Some(sign_in("a"));
    phone.plugins.insert("netslack".into(), true);
    phone.turn(relay, |core| sign_in_share(core, "slack", ""));
    phone.turn(relay, |core| sign_in_kept(core, 1, "slack"));
    phone.turn(relay, |core| sign_in_kept(core, 2, "discord"));
    let first = phone.ends[0].1.as_deref().and_then(Json::read).unwrap();
    assert_eq!((first.get("cookies").unwrap().get_str("token"), &phone.ends[1]), (Some("a"), &(2, None)));
    phone.turn(relay, |core| sign_ins_asked(core, 3, r#"{"what":{"held":{}}}"#));
    let answer = phone.ends[2].1.as_deref().and_then(Json::read).unwrap();
    assert!(answer.get("entries").unwrap().get("slack").is_some());
    phone.device.turn(sign_ins_end);
    phone.turn(relay, |core| sign_ins_asked(core, 4, "{}"));
    phone.turn(relay, |core| sign_ins_pull(core, 5));
    assert_eq!(phone.ends[3..], [(4, Some(r#"{"entries":{}}"#.into())), (5, None)]);
}
