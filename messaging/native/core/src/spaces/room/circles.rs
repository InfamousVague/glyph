//! What a circle can read of this person's room. Agent rooms have their own shelves.
use super::{Rooms, read, shown::RoomPerson};
use crate::circles::pages::{Roll, Writer};

/// As with the room's visible map, an update keeps an existing entry in
/// place, a departure drops it and a new arrival goes at the end. Within a
/// single update the room publishes people in id order.
pub(super) fn arrivals<'a>(order: &mut Vec<String>, present: impl Iterator<Item = &'a String>) {
    let mut new: std::collections::BTreeSet<_> = present.collect();
    order.retain(|id| new.remove(id));
    order.extend(new.into_iter().cloned());
}

impl Rooms {
    pub(crate) fn place(&self, name: &str) -> Option<(u32, bool)> {
        self.all
            .iter()
            .find(|(number, room)| room.space.room == name && !self.alone.contains_key(number))
            .map(|(&number, room)| (number, room.opened))
    }

    pub(crate) fn blend_room(&self, number: u32) -> Option<&str> {
        let room = self.all.get(&number)?;
        (room.space.blend && !self.alone.contains_key(&number)).then_some(&room.space.room)
    }

    pub(crate) fn circle_places(&self) -> std::collections::BTreeMap<&str, u32> {
        let mut places = std::collections::BTreeMap::new();
        for (number, room) in &self.all {
            if !self.alone.contains_key(number) {
                places.entry(room.space.room.as_str()).or_insert(*number);
            }
        }
        places
    }

    /// Reads each message once, and afterwards only one that changed.
    pub(crate) fn circle_roll(&self, name: &str, number: Option<u32>, roll: &mut Roll) -> bool {
        let Some(number) = number else {
            if roll.number.is_none() {
                return false;
            }
            *roll = Roll::default();
            return true;
        };
        let Some(shelves) = self.shelves.as_ref() else { return false };
        let room = &self.all[&number];
        let news = &room.news;
        let whole = roll.number != Some(number) || news.whole;
        let everyone = whole || news.everyone;
        if !everyone && news.people.is_empty() && news.messages.is_empty() && !news.state {
            return false;
        }
        let books = shelves.read(name);
        let person = |id: &str| -> RoomPerson { room.person(id, books) };
        if everyone {
            roll.people = room.known(books).into_iter().map(|id| (id.clone(), person(&id))).collect();
        } else {
            for id in &news.people {
                roll.people.insert(id.clone(), person(id));
            }
        }
        if everyone || !news.people.is_empty() {
            // A circle can first open after several greetings, or switch
            // room handles. Seed it with the same order a live viewer saw.
            if roll.number != Some(number) {
                roll.present.clone_from(&room.arrivals);
            }
            arrivals(&mut roll.present, room.people.keys());
        }
        roll.number = Some(number);
        roll.receiving = room.shown.as_ref().is_some_and(|it| it.receiving);
        if whole {
            roll.clear();
            for row in shelves.page(name, None, usize::MAX) {
                if let Some(message) = read(&row) {
                    roll.insert(message.id.clone(), Writer::from(message));
                }
            }
        } else {
            for id in &news.messages {
                if let Some(message) = shelves.message(name, id).and_then(|row| read(&row)) {
                    roll.insert(id.clone(), Writer::from(message));
                } else {
                    roll.remove(id);
                }
            }
        }
        true
    }
}

#[test]
fn roster_namesakes_keep_arrival_order_on_late_attachment() {
    // Round 117 of the exhaustive Dart roster: two people both called Dee.
    let mut history = Vec::new();
    let eight = String::from("person-8");
    let twelve = String::from("person-12");
    arrivals(&mut history, [&eight].into_iter());
    arrivals(&mut history, [&twelve, &eight].into_iter());
    let mut attached = history.clone();
    arrivals(&mut attached, [&twelve, &eight].into_iter());
    assert_eq!(attached, ["person-8", "person-12"]);
    arrivals(&mut attached, [&twelve].into_iter());
    arrivals(&mut attached, [&twelve, &eight].into_iter());
    assert_eq!(attached, ["person-12", "person-8"]);
}
