//! What the network asks of other parts of the core that are still whoever runs it.
use crate::running::{Core, circle_relays, may_move as ask_may_move};
use crate::wire;

wire! {
    /// A circle with relays that its members keep for it.
    pub struct RelaysOfCircle {
        /// Its seed, and its name.
        pub circle: String,
        pub name: String,
        /// By grants that are signed and hold now.
        pub relays: Vec<RelayOfCircle>,
    }
    pub struct RelayOfCircle {
        /// Its key, which is its name.
        pub name: String,
        /// `ghost-relay://<name>?via=…`: its `via` is one of Uplink's.
        pub address: String,
        /// The account of whoever keeps it.
        pub host: String,
        /// Their device on the direct network, where they let the circle reach them straight; empty otherwise.
        pub direct: String,
    }
    pub struct CirclesReach {
        /// The person chose Direct, it is on, and it may be used straight.
        pub direct: bool,
        pub circles: Vec<RelaysOfCircle>,
    }
    /// Whether the app may move to another relay by itself.
    pub struct MayMove {
        /// The person leaves the choice of a relay to the app.
        pub picks: bool,
        /// A move would break off a call.
        pub in_call: bool,
    }
}

/// Does `then` with whether the app may look for a nearer relay and move to it.
pub fn may_move(core: &mut Core, then: impl FnOnce(&mut Core, bool) + Send + 'static) {
    ask_may_move(core, move |core, said| {
        then(core, said.is_some_and(|it| it.picks && !it.in_call));
    });
}

/// The same with whether a move would break off a call. That is not known where nobody says.
pub fn in_a_call(core: &mut Core, then: impl FnOnce(&mut Core, bool) + Send + 'static) {
    ask_may_move(core, move |core, said| {
        then(core, said.is_none_or(|it| it.in_call));
    });
}

/// The circles that have relays, and whether they can be reached.
pub fn circles(core: &mut Core, then: impl FnOnce(&mut Core, Option<CirclesReach>) + Send + 'static) {
    circle_relays(core, move |core, said| {
        then(core, said);
    });
}

use super::{
    board::{self, Letter, Way},
    direct,
};
use crate::json::Map;
use crate::packets::{digits, envelope::Envelope};

/// Cards go by a free route other than Direct. They never wake another app.
pub fn say_direct(core: &mut Core, who: &str, body: Map, routes: Vec<String>, then: impl FnOnce(&mut Core, bool) + Send + 'static) {
    let Some(to) = digits(who) else { return then(core, false) };
    let key = core.net.board.keys.get(&to).copied();
    let mut letter = Letter::new(to, key, Envelope::new("p2p", body, core.now));
    letter.only = Some(routes);
    board::send(core, letter, Box::new(move |core, how| then(core, how.via.is_some())));
}

/// A ledger comparison and everything asked for in it stay on the proved line.
pub fn on_line(core: &mut Core, who: &str, line: u32, e: Envelope, then: impl FnOnce(&mut Core) + Send + 'static) {
    let Some(to) = digits(who) else { return };
    if direct::proved_node(core, who, line).is_none() || !direct::may_link(core, who) {
        return;
    }
    let key = core.net.board.keys.get(&to).copied();
    let mut letter = Letter::new(to, key, e);
    letter.answers = Some(Way { route: direct::ID.into(), line, ..Way::default() });
    board::send(core, letter, Box::new(move |core, _| then(core)));
}

/// Locates a friend's board by asking for the reply on the radio alone.
pub(super) fn radio_hello(core: &mut Core, to: crate::packets::Name, key: [u8; 32], then: super::board::Then) {
    let mut hello = crate::packets::envelope::Envelope::new("loraHi", Default::default(), core.now);
    hello.ack = true;
    let mut letter = super::board::Letter::new(to, Some(key), hello);
    letter.only = Some(vec!["lora".into()]);
    super::board::send(core, letter, then);
}
