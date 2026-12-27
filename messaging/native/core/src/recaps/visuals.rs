//! The dashboard supplies only the rows its filter has already admitted. Return
//! their positions so every mark opens the original message and its attachments.
use super::insights::{RecapInsightTopic, RecapItem, cards, indexes, items};
use super::shown;
use crate::{calls, wire};
use std::collections::HashMap;
use std::rc::Rc;

wire! {
    pub struct RecapMention {
        pub chat: u32,
        pub position: u32,
    }
    /// Many mentions may share one conversation. Send its rows just once.
    pub struct RecapMentions {
        pub chats: Vec<Vec<u32>>,
        pub runs: Vec<RecapMention>,
    }
    pub struct RecapContact {
        pub person: String,
        pub network: String,
    }
    pub struct RecapTree {
        pub root: u32,
        pub branches: Vec<Vec<u32>>,
    }
    pub struct RecapTide {
        pub name: String,
        pub buckets: Vec<Vec<u32>>,
    }
    pub struct RecapSpeechTime {
        pub start: i64,
        pub end: i64,
    }
}

calls! {
    now {
        pub fn recap_ping(row: RecapItem) -> bool {
            items(&cards(vec![row], true))[0].pings()
        }

        pub fn recap_mentions(rows: Vec<RecapItem>) -> RecapMentions {
            let cards = cards(rows, true);
            let items = items(&cards);
            let index = indexes(&items);
            let mut chats = Vec::new();
            let mut shared = HashMap::new();
            let runs = shown::mentions(&items).into_iter().map(|mention| {
                let chat = *shared.entry(Rc::as_ptr(&mention.chat)).or_insert_with(|| {
                    chats.push(mention.chat.iter().map(&index).collect());
                    (chats.len() - 1) as u32
                });
                RecapMention { chat, position: mention.after as u32 }
            }).collect();
            RecapMentions { chats, runs }
        }

        /// A page may ask for only a few of the mentions, in any order.
        pub fn recap_around(chats: Vec<Vec<RecapItem>>, runs: Vec<RecapMention>, radius: u32) -> Vec<u32> {
            let rooms: Vec<_> = chats.into_iter().map(|rows| cards(rows, true)).collect();
            let chats: Vec<_> = rooms.iter().map(|room| Rc::new(items(room))).collect();
            let all: Vec<_> = chats.iter().flat_map(|chat| chat.iter().copied()).collect();
            let index = indexes(&all);
            let mentions: Vec<_> = runs.into_iter().filter_map(|run| {
                let chat = chats.get(run.chat as usize)?.clone();
                let after = run.position as usize;
                (after < chat.len()).then_some(shown::Mention { chat, after })
            }).collect();
            shown::around(&mentions, (radius as usize).min(all.len())).iter().map(&index).collect()
        }

        /// An address book link and its network are local facts supplied by the host.
        pub fn recap_across(rows: Vec<RecapItem>, contacts: Vec<Option<RecapContact>>) -> Vec<RecapInsightTopic> {
            let mut cards = cards(rows, false);
            let people: HashMap<_,_> = cards.iter_mut().zip(contacts).filter_map(|(card, contact)| {
                let contact = contact?;
                card.chat.network = contact.network;
                Some((std::ptr::from_ref(&*card), contact.person))
            }).collect();
            let items = items(&cards);
            let index = indexes(&items);
            shown::across(&items, |card| people.get(&std::ptr::from_ref(card)).cloned())
                .into_iter().map(|run| RecapInsightTopic {
                    name: run[0].card.chat.title.clone(),
                    rows: run.iter().map(&index).collect(),
                }).collect()
        }

        pub fn recap_links(rows: Vec<RecapItem>) -> Vec<RecapInsightTopic> {
            let cards = cards(rows, false);
            let items = items(&cards);
            let index = indexes(&items);
            shown::links(&items).into_iter().map(|(name, run)| RecapInsightTopic {
                name, rows: run.iter().map(&index).collect(),
            }).collect()
        }

        pub fn recap_trees(rows: Vec<RecapItem>) -> Vec<RecapTree> {
            let cards = cards(rows, false);
            let items = items(&cards);
            let index = indexes(&items);
            shown::trees(&items).into_iter().map(|tree| RecapTree {
                root: index(&tree.root),
                branches: tree.branches.iter().map(|run| run.iter().map(&index).collect()).collect(),
            }).collect()
        }

        pub fn recap_tides(rows: Vec<RecapItem>, now: i64, hours: i64) -> Vec<RecapTide> {
            // The UI uses microseconds. Scale the span too, so neither end of the
            // window nor an internal bucket boundary can move through rounding.
            if hours <= 0 || hours > i64::MAX / crate::time::HOUR / 1000 / 24 {
                return Vec::new();
            }
            let cards = cards(rows, false);
            let items = items(&cards);
            let index = indexes(&items);
            shown::tides(&items, now, hours * 1000).into_iter().map(|(name, parts)| RecapTide {
                name, buckets: parts.iter().map(|run| run.iter().map(&index).collect()).collect(),
            }).collect()
        }

        /// A pause belongs to nobody. Overlapping speech takes the first saved line.
        pub fn recap_speaker(lines: Vec<RecapSpeechTime>, at: i64) -> Option<u32> {
            lines.iter().position(|line| (line.start..line.end).contains(&at)).map(|i| i as u32)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::insights::sample;
    use super::*;

    #[test]
    fn mentions_share_the_chat_and_overlap_once_even_for_a_subset_of_runs() {
        let mut rows: Vec<_> = (0..5).rev().map(|n| sample("circle", n, "line")).collect();
        for row in &mut rows {
            row.event.room = Some("A".into());
        }
        rows[1].event.room = Some("B".into());
        rows[1].event.mine = true;
        rows[1].event.tagged = true;
        rows[2].event.tagged = true;
        rows[3].named = true;
        assert!(!recap_ping(rows[1].clone()));
        assert!(recap_ping(rows[3].clone()));
        let found = recap_mentions(rows.clone());
        assert_eq!(found.chats, [vec![0, 2, 3, 4]]);
        assert_eq!(found.runs, [RecapMention { chat: 0, position: 1 }, RecapMention { chat: 0, position: 2 }]);
        let chats: Vec<Vec<_>> = found.chats.iter().map(|room| room.iter().map(|&i| rows[i as usize].clone()).collect()).collect();
        assert_eq!(recap_around(chats.clone(), found.runs[1..].to_vec(), 1), [1, 2, 3]);
        assert_eq!(recap_around(chats.clone(), found.runs.clone(), 0), [1, 2]);
        assert_eq!(recap_around(chats, found.runs, 2), [0, 1, 2, 3]);
    }

    #[test]
    fn handoffs_use_the_supplied_network_and_ignore_unlinked_rows_and_groups() {
        let mut rows: Vec<_> = ["group", "a", "b", "a", "stranger"].map(|name| sample(name, 4, "same text")).into();
        rows[0].kind = "chat".into();
        let link = |network: &str| Some(RecapContact { person: "someone".into(), network: network.into() });
        let mut links = vec![link("other"), link("one"), link("one"), link("one"), None];
        assert!(recap_across(rows.clone(), links.clone()).is_empty());
        links[2] = link("two");
        assert_eq!(recap_across(rows, links), [RecapInsightTopic { name: "a".into(), rows: vec![1, 2, 3] }]);
    }

    #[test]
    fn quoted_and_threaded_replies_keep_their_filtered_positions() {
        let mut rows: Vec<_> = [("a", "d", 1), ("b", "e", 2), ("a", "c", 3), ("b", "x", 3), ("b", "y", 3), ("a", "b", 4), ("a", "a", 5)]
            .map(|(room, id, ago)| {
                let mut row = sample(room, -ago, "reply");
                row.event.id = Some(id.into());
                row
            })
            .into();
        rows[0].event.reply = Some("a".into());
        rows[1].event.reply = Some("a".into());
        rows[2].event.reply = Some("b".into());
        rows[2].event.thread = Some("a".into());
        rows[2].event.tagged = true;
        rows[3].event.reply = Some("y".into());
        rows[4].event.reply = Some("x".into());
        rows[5].event.thread = Some("a".into());
        assert_eq!(recap_trees(rows), [RecapTree { root: 6, branches: vec![vec![2, 5], vec![0]] }]);
    }

    #[test]
    fn topic_tides_keep_the_open_start_and_closed_end_down_to_a_microsecond() {
        const NOW: i64 = 12_000_000_937;
        let hour = crate::time::HOUR * 1000;
        let rows = [("b", -1), ("a", 0), ("b", hour / 2), ("a", hour - 1), ("a", hour)].map(|(room, ago)| sample(room, NOW - ago, "#roof #roof"));
        let mut buckets = vec![Vec::new(); 24];
        buckets[0] = vec![3];
        buckets[11] = vec![2];
        buckets[23] = vec![1];
        assert_eq!(recap_tides(rows.into(), NOW, 1), [RecapTide { name: "#roof".into(), buckets }]);
    }

    #[test]
    fn the_first_speaker_wins_an_overlap_but_not_a_pause() {
        let speech = vec![RecapSpeechTime { start: 8, end: 10 }, RecapSpeechTime { start: 9, end: 11 }];
        assert_eq!([7, 8, 9, 10, 11].map(|at| recap_speaker(speech.clone(), at)), [None, Some(0), Some(0), Some(1), None]);
    }
}
