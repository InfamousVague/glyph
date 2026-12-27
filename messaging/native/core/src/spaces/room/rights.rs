//! Who may do what in a room: by its roster, by the circles it is of, and by what stands between this device and the room.
use super::Room;
use crate::circles::{Tag, may_moderate};
use crate::spaces::kept::Books;
use crate::spaces::message::Message;
use crate::spaces::roster::{LISTENER, Perm};

/// How often in a row somebody's id may have become another.
const MOVES: usize = 8;

fn is_in(all: &[String], id: &str) -> bool {
    all.binary_search_by(|it| it.as_str().cmp(id)).is_ok()
}

impl Room {
    /// The id somebody goes by now.
    pub fn goes_by<'a>(&'a self, id: &'a str) -> &'a str {
        (0..MOVES).fold(id, |id, _| self.names.moved.get(id).map_or(id, String::as_str))
    }
    /// Whether two ids are one person's.
    pub fn is_one(&self, a: &str, b: &str) -> bool {
        a == b || self.goes_by(a) == self.goes_by(b)
    }
    fn is_principal(&self, id: &str, message: &Message) -> bool {
        let principal = message.agent.as_ref().and_then(|it| it.get("d")?.get("pid")?.str());
        principal.is_some_and(|it| self.is_one(it, id))
    }

    /// Whether the circle lets somebody write here.
    pub fn posts(&self, id: &str) -> bool {
        let may = |id| is_in(&self.told.but, id) != self.told.open;
        may(id) || may(self.goes_by(id))
    }
    /// Whether nothing somebody says is heard.
    pub fn is_shut(&self, id: &str) -> bool {
        self.roster.banned.contains(id) || is_in(&self.told.removed, id)
    }
    /// Whether they may write in the chat, or in a thread, which is also what it takes to vote.
    pub fn writes(&self, id: &str, in_thread: bool) -> bool {
        self.roster.can(id, Perm::to_write(in_thread)) && !self.is_shut(id)
    }
    /// The same of this device's person, who may be out of the space or have to pay first.
    pub fn may_write(&self, in_thread: bool) -> bool {
        let told = &self.told;
        self.out.is_none() && !told.out_of_blend && (!told.paid || told.can_pay) && self.posts(&self.me) && self.writes(&self.me, in_thread)
    }
    pub fn may_react(&self) -> bool {
        self.out.is_none() && self.roster.can(&self.me, Perm::Comment)
    }

    /// Whether somebody runs the circle the space is of.
    fn runs_circle(&self, id: &str) -> bool {
        is_in(&self.told.admins, id)
    }
    /// Whether `by` runs a space of the circle's that websites show, and `target` doesn't.
    pub fn runs_for_pages(&self, by: &str, target: &str) -> bool {
        self.space.is_open() && self.runs_circle(by) && !self.runs_circle(target) && !self.roster.is_owner(target)
    }
    /// Whether `by` may moderate `target` in a blend, where that one writes from `tag`, or from the circle they last said.
    pub fn moderates(&self, by: &str, target: &str, tag: Option<&Tag>) -> bool {
        let tag = tag.or_else(|| self.tags.get(target));
        self.space.blend && may_moderate(&self.places, &self.told.host, &[by, self.goes_by(by)], &[target, self.goes_by(target)], tag)
    }

    pub fn may_mute(&self, by: &str, target: &str) -> bool {
        self.may(by, Perm::MuteOthers, target) || self.moderates(by, target, None)
    }
    pub fn may_remove(&self, by: &str, target: &str) -> bool {
        self.may(by, Perm::RemoveMembers, target) || self.moderates(by, target, None)
    }
    fn may(&self, by: &str, what: Perm, target: &str) -> bool {
        self.roster.can(by, what) && self.roster.outranks(by, target)
    }
    /// Whether `by` may take away what `writer` wrote, from the circle of `tag` in a blend.
    pub fn may_delete_of(&self, by: &str, writer: &str, tag: Option<&Tag>) -> bool {
        by == writer || self.roster.is_owner(by) || self.may(by, Perm::ManageMessages, writer) || self.moderates(by, writer, tag)
    }
    /// The same of a message, which the person an agent wrote it for may take away too.
    pub fn may_delete(&self, by: &str, message: &Message) -> bool {
        self.may_delete_of(by, &message.from, message.circle.as_ref()) || self.is_principal(by, message)
    }

    /// Whether the automod looks at nothing somebody writes.
    pub fn is_exempt(&self, id: &str) -> bool {
        self.is_one(id, &self.me) || self.is_moderator(id)
    }
    pub fn is_moderator(&self, id: &str) -> bool {
        self.roster.is_owner(id) || self.roster.can(id, Perm::ManageMessages) || self.runs_circle(id)
    }
    /// Whether `by` may let through a message that waits, or take it away.
    pub fn lets_through(&self, by: &str, message: &Message) -> bool {
        self.roster.is_owner(by)
            || self.may(by, Perm::ManageMessages, &message.from)
            || self.runs_circle(by)
            || self.moderates(by, &message.from, message.circle.as_ref())
    }
    /// Whether this device's person has any of what waits to look through.
    pub fn reviews(&self, books: &Books) -> bool {
        let some = || books.held().iter().filter_map(super::read).any(|it| self.lets_through(&self.me, &it));
        self.is_moderator(&self.me) || (self.space.blend && some())
    }

    /// Whether this device's person may sign what the space is run by.
    pub fn manages(&self) -> bool {
        self.roster.can_manage(&self.me) && !self.key.is_empty()
    }
    pub fn is_stage(&self) -> bool {
        self.roster.newcomer == LISTENER
    }
    /// Whether somebody is heard in the call.
    pub fn speaks(&self, id: &str) -> bool {
        self.roster.can(id, Perm::Speak) && !self.mutes.contains(id)
    }
    pub fn is_muted(&self, id: &str) -> bool {
        self.roster.muted.contains(id) || self.mutes.contains(id)
    }
    /// Whether they are a stage's audience.
    pub fn listens(&self, id: &str) -> bool {
        self.is_stage() && !self.roster.can(id, Perm::Speak) && !self.roster.can(id, Perm::Video)
    }

    /// Whether the messages are coming in, and those that are here not shown yet.
    pub fn receives(&self) -> bool {
        self.opened && !self.dropped && self.out.is_none() && !self.told.out_of_blend && !self.arrived
    }
}
