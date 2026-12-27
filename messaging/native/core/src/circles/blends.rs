//! What becomes of a circle's record when a blend is opened, changed or ended in it. The rest of blends is the space's
//! room: there the host's list goes round, and what a guest says to the host.
use super::blend::{Host, Invited, Said, greeting, open_said};
use super::change::Change;
use super::doing::change_by;
use super::engine::Circles;
use super::links::Invite;
use super::outside::circle_done;
use super::record::Circle;
use super::rights::CircleRight;
use super::shown::CircleDid;
use crate::crypto::random;
use crate::running::Core;

/// Opens a space to other circles, or ends that: first for the circles in it, which are to hear of it.
pub(super) fn open(core: &mut Core, seed: &str, space: &str, on: bool, then: impl FnOnce(&mut Core, CircleDid) + Send + 'static) {
    if on {
        let (space, fresh) = (space.to_owned(), random());
        return change_by(core, seed, move |_| Some(Change::Blend { space: space.clone(), host: Some(Host::new(&fresh)) }), then);
    }
    let (of, room) = (seed.to_owned(), space.to_owned());
    let hosts = core.circles.held(seed).and_then(|circle| circle.record.space(space)?.host()).is_some();
    if !hosts {
        return then(core, CircleDid::Same);
    }
    leave_out(
        core,
        seed,
        space,
        |_| true,
        move |core, did| {
            if did == CircleDid::Refused {
                return then(core, did);
            }
            change_by(core, &of, move |_| Some(Change::Blend { space: room.clone(), host: None }), then);
        },
    );
}

/// Changes what the record of the host says of its blend, by how it is then. `next`: none where there is nothing to do.
fn set(
    core: &mut Core,
    seed: &str,
    space: &str,
    next: impl Fn(&Host) -> Option<Host> + Send + 'static,
    then: impl FnOnce(&mut Core, CircleDid) + Send + 'static,
) {
    let space = space.to_owned();
    let make = move |circle: &Circle| {
        let host = next(&circle.record.space(&space)?.host()?)?;
        Some(Change::Blend { space: space.clone(), host: Some(host) })
    };
    change_by(core, seed, make, then);
}

/// Takes circles out of a blend, which goes on under another key.
pub(super) fn leave_out(
    core: &mut Core,
    seed: &str,
    space: &str,
    gone: impl Fn(&Invited) -> bool + Send + 'static,
    then: impl FnOnce(&mut Core, CircleDid) + Send + 'static,
) {
    let key = random();
    set(core, seed, space, move |host| host.without(&key, &gone), then);
}

/// Makes an invite for one circle more; its link is what is said of the work.
pub(super) fn invite(core: &mut Core, work: u32, seed: &str, space: &str, to: &str) {
    make_invite(core, seed, space, to, move |core, invite| match invite {
        Some(invite) => circle_done(core, work, CircleDid::Done, &invite.link(None)),
        None => circle_done(core, work, CircleDid::Refused, ""),
    });
}

fn make_invite(core: &mut Core, seed: &str, space: &str, to: &str, then: impl FnOnce(&mut Core, Option<Invite>) + Send + 'static) {
    let (secret, to, now) = (random(), to.to_owned(), core.now);
    let (of, room) = (seed.to_owned(), space.to_owned());
    set(
        core,
        seed,
        space,
        move |host| host.inviting(&secret, &to, now),
        move |core, did| {
            let invite = core.circles.held(&of).and_then(|circle| {
                let space = circle.record.space(&room)?;
                let host = space.host()?;
                host.invite(&circle.record, space, &super::blend::blend_id(&crate::files::hex(&secret)))
            });
            then(core, invite.filter(|_| did == CircleDid::Done));
        },
    );
}

/// When both circles are here the invite stays on this device. Take it back if the second change fails.
pub(super) fn bring(core: &mut Core, work: u32, seed: &str, space: &str, guest: &str) {
    let Some(c) = core
        .circles
        .held(guest)
        .filter(|c| c.seed != seed && c.record.space(space).is_none() && c.record.may(core.circles.my_id(), None, CircleRight::Spaces))
    else {
        return circle_done(core, work, CircleDid::Refused, "");
    };
    let (host, room, guest, name) = (seed.to_owned(), space.to_owned(), guest.to_owned(), c.record.name.clone());
    make_invite(core, seed, space, &name, move |core, invite| {
        let Some(invite) = invite else { return circle_done(core, work, CircleDid::Refused, "") };
        let id = invite.guest().id();
        join(core, &guest, invite, None, move |core, did| {
            if did == CircleDid::Done {
                circle_done(core, work, did, "");
            } else {
                not_sent(core, &host, &room, &id, move |core, _| circle_done(core, work, CircleDid::Refused, ""));
            }
        });
    });
}

/// Lets go of an invite that never went out.
pub(super) fn not_sent(core: &mut Core, seed: &str, space: &str, id: &str, then: impl FnOnce(&mut Core, CircleDid) + Send + 'static) {
    let id = id.to_owned();
    set(core, seed, space, move |host| host.not_sent(&id), then);
}

/// Takes in another circle's blend as a space of this one.
pub(super) fn join(core: &mut Core, seed: &str, invite: Invite, grouping: Option<String>, then: impl FnOnce(&mut Core, CircleDid) + Send + 'static) {
    let now = core.now;
    change_by(core, seed, move |_| Some(Change::JoinBlend { invite: invite.clone(), grouping: grouping.clone(), now }), then);
}

impl Circles {
    /// The circle that hosts the blend of a space, where the person may change its spaces.
    fn host_of(&self, space: &str) -> Option<(&Circle, Host)> {
        let mut hosts = self.all.iter().filter_map(|circle| Some((circle, circle.record.space(space)?.host()?)));
        hosts.next().filter(|(circle, _)| circle.record.may(self.my_id(), None, CircleRight::Spaces))
    }
}

/// What a guest circle said in the room of a blend that is hosted here: `hi` with what it is called now, or `bye`.
pub(super) fn heard(core: &mut Core, space: &str, id: &str, what: &str, sealed: &str) {
    let said = core.circles.host_of(space).and_then(|(circle, host)| Some((circle.seed.clone(), open_said(host.circle(id)?, what, space, sealed)?)));
    let (Some((seed, said)), id) = (said, id.to_owned()) else { return };
    match what {
        "hi" => greeted(core, &seed, space, id, said),
        "bye" => leave_out(core, &seed, space, move |one| one.id() == id, |_, _| ()),
        _ => {}
    }
}
fn greeted(core: &mut Core, seed: &str, space: &str, id: String, said: Said) {
    let now = core.now;
    set(core, seed, space, move |host| host.heard(&id, &said, now), |_, _| ());
}

/// Where the person has both circles, the host's record says of the guest what the guest would say of itself.
pub(super) fn greet_own(core: &mut Core) {
    let (now, circles) = (core.now, &*core.circles);
    let mut found = vec![];
    for circle in circles.all.iter().filter(|circle| circle.record.signature.is_some() && circle.record.can_sign(circles.my_id())) {
        for space in &circle.record.spaces {
            let Some((guest, (host, blend))) = space.guest().zip(circles.host_of(&space.seed)) else { continue };
            let said = Said { body: greeting(&circle.record), owner: circle.owner.clone() };
            if blend.heard(&guest.id(), &said, now).is_some() {
                found.push((host.seed.clone(), space.seed.clone(), guest.id(), said));
            }
        }
    }
    found.into_iter().for_each(|(seed, space, id, said)| greeted(core, &seed, &space, id, said));
}
