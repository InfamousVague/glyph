//! Whose an envelope is that came, by its kind: friends', the list of people's, the rail's, the circles', or for whoever
//! runs the core.
//!
//! A part that has not begun yet, or doesn't know yet who is whose friend, can't take one. It waits for that part and is
//! neither answered nor remembered as having come: its sender has it still and says it again, should this device end here.
use super::board::{self, Logged, NetCame, Way};
use super::own;
use crate::files::hex;
use crate::friends;
use crate::json::Json;
use crate::packets::Name;
use crate::packets::envelope::Envelope;
use crate::people::{self, outside::OWN_HELLO};
use crate::running::{Core, net_came};
use crate::{circles, rail};

/// Who takes an envelope.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Part {
    Direct,
    Ledger,
    Friends,
    People,
    Rail,
    Circles,
    /// A part that is not the core's.
    Host,
}

/// One that waits until its part can take it. `owed`: nobody took it yet, and it was not answered.
struct Late {
    part: Part,
    came: Came,
    owed: bool,
}

#[derive(Clone)]
struct Came {
    from: Name,
    way: Way,
    envelope: Envelope,
    sealed: bool,
}

/// No more than this many wait; and what a stranger says takes none of the last places, which are for those who are known.
pub const LATE_MOST: usize = 1000;
const STRANGERS_MOST: usize = 250;

#[derive(Default)]
pub struct Line {
    all: Vec<Late>,
    /// One of the account's own found no room in it.
    pub full: bool,
}

impl Line {
    /// Whether something that `who` sent is in it.
    pub fn has_of(&self, who: &Name) -> bool {
        self.all.iter().any(|it| it.came.from == *who)
    }
}

/// Who takes one of this kind.
fn takers(core: &Core, envelope: &Envelope) -> &'static [Part] {
    match &*envelope.kind {
        "p2p" if super::direct::begun(core) => &[Part::Direct],
        "ldg" if core.net.ledger.active() => &[Part::Ledger],
        OWN_HELLO => &[Part::Friends, Part::People, Part::Rail, Part::Host],
        "voice" if envelope.says("t") == Some("circle") => &[Part::Circles],
        rail::KIND => &[Part::Rail],
        kind if friends::KINDS.contains(&kind) => &[Part::Friends],
        kind if people::KINDS.contains(&kind) => &[Part::People],
        _ => &[Part::Host],
    }
}

fn can_take(core: &Core, part: Part, it: &Came) -> bool {
    match part {
        Part::Direct => super::direct::ready(core, &it.from),
        Part::Ledger => true,
        Part::Friends => friends::can_hear(core, &hex(&it.from), &it.envelope.kind),
        // The list may already be open while its owner's key is locked. Leave signed vouches unacknowledged until
        // they can be checked against this account's key and merged with its stored vouches.
        Part::People if matches!(it.envelope.kind.as_str(), "vouch" | "vouch-mine") => core.people.is_of(&hex(&core.net.board.me())),
        Part::People => core.people.ready,
        Part::Circles => core.people.ready && core.circles.is_somebodys(),
        Part::Rail | Part::Host => true,
    }
}

/// Something new came, sealed.
pub fn came(core: &mut Core, from: Name, way: Way, envelope: Envelope, once: bool) {
    let it = Came { from, way, envelope, sealed: true };
    let (now, late): (Vec<_>, Vec<_>) = takers(core, &it.envelope).iter().partition(|part| can_take(core, **part, &it));
    let owed = now.is_empty();
    if owed {
        core.net.board.packets.untake(&from, &it.envelope, once);
    } else {
        answer(core, &it);
    }
    late.into_iter().for_each(|part| wait(core, part, &it, owed));
    now.into_iter().for_each(|part| give(core, part, &it));
}

/// Someone whose key is not held, or who asks again, asks to be a friend. Nothing says that it is from whom it says.
pub fn greeted(core: &mut Core, from: Name, way: Way, envelope: Envelope) {
    let it = Came { from, way, envelope, sealed: false };
    if can_take(core, Part::People, &it) { give(core, Part::People, &it) } else { wait(core, Part::People, &it, false) }
}

fn answer(core: &mut Core, it: &Came) {
    board::say_it_came(core, it.from, it.way.clone(), &it.envelope);
    if board::is_listed(&it.envelope) {
        board::log(core, Logged::Came, &it.from, &it.envelope.id, &it.way.route);
    }
}

fn wait(core: &mut Core, part: Part, came: &Came, owed: bool) {
    let own = came.from == core.net.board.me();
    let line = &mut core.net.board.waits;
    let has = |it: &Late| it.part == part && it.came.from == came.from && it.came.envelope.id == came.envelope.id;
    if line.all.iter().any(has) {
        return;
    }
    if part == Part::Direct && line.all.iter().filter(|it| it.part == Part::Direct).count() >= 64 {
        return;
    }
    let most = if came.sealed { LATE_MOST } else { STRANGERS_MOST };
    if line.all.len() < most { line.all.push(Late { part, came: came.clone(), owed }) } else { line.full |= own }
}

/// Gives the parts what they can take by now, in the order it came.
pub fn go_on(core: &mut Core) {
    if core.net.board.waits.all.is_empty() {
        return;
    }
    let mut all = std::mem::take(&mut core.net.board.waits.all);
    let due: Vec<_> = all.extract_if(.., |it| can_take(core, it.part, &it.came)).collect();
    core.net.board.waits.all = all;
    if due.is_empty() {
        return;
    }
    for Late { part, came, owed } in due {
        if owed {
            let now = core.now;
            core.net.board.packets.take_after_all(now, &came.from, &came.envelope);
            answer(core, &came);
        }
        give(core, part, &came);
    }
    own::taken_in(core);
}

fn give(core: &mut Core, part: Part, it: &Came) {
    let (from, mine, envelope) = (hex(&it.from), it.from == core.net.board.me(), &it.envelope);
    match part {
        Part::Direct => super::direct::hear(core, &from, &it.way, envelope),
        Part::Ledger => super::ledger::hear(core, &from, &it.way, envelope),
        Part::Friends => friends::hear(core, &from, mine, it.way.device.as_deref(), &it.way.route, envelope.clone()),
        Part::People => people::hear(core, &from, &envelope.kind, &Json::Map(envelope.body.clone()), it.sealed),
        Part::Rail if mine => rail::hear(core, &envelope.kind, &envelope.body),
        Part::Rail => {}
        Part::Circles => circles::invited(core, &from, &Json::Map(envelope.body.clone())),
        Part::Host => {
            let Way { route, device, address, line } = it.way.clone();
            // Without the key that was offered with it, which was taken in.
            let notice = super::adapter::notice(&envelope.kind);
            let envelope = Envelope { fs: None, ..envelope.clone() }.write();
            net_came(core, NetCame { from, route, device, address, line, envelope, notice });
        }
    }
}
