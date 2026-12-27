//! Front-page stories point into the local rows. Photos, chat handles and contact details stay on the device.
use super::day::{Card, Line};
use super::front;
use super::launcher::RecapCard;
use crate::{calls, wire};

wire! {
    pub struct RecapCoverContact {
        pub named: bool,
        pub business: bool,
    }
    pub struct RecapCoverRow {
        pub card: RecapCard,
        /// Present for phone conversations, including conversations with no identified participants.
        pub contacts: Option<Vec<RecapCoverContact>>,
    }
    pub struct RecapPicture {
        pub event: u32,
        pub file: u32,
    }
    pub struct RecapStory {
        pub row: u32,
        pub headline: String,
        pub line: String,
        pub by: Option<u32>,
        pub picture: Option<RecapPicture>,
    }
}

calls! {
    now {
        /// Use card identities for the lead, and positions for all references back into these particular rows.
        pub fn recap_front(rows: Vec<RecapCoverRow>, now: i64, lead: Option<&str>, most: Option<i64>) -> Vec<RecapStory> {
            let (cards, summaries): (Vec<Card>, Vec<_>) = rows.into_iter().map(|mut row| {
                let summary = row.card.summary.take();
                let mut card = Card::from(row.card);
                std::mem::swap(&mut card.opens, &mut card.chat.source);
                if let Some(people) = row.contacts {
                    card.chat.known = people.iter().any(|p| p.named && !p.business);
                }
                (card, summary)
            }).unzip();
            let page = front::page_with_limit(&cards, |i, _| summaries[i].clone(), now, lead, most.map(|n| usize::try_from(n.max(0)).unwrap_or(usize::MAX)));
            page.into_iter().map(|(i, story)| {
                let index = |line: &Line| cards[i].lines.iter().position(|it| std::ptr::eq(it, line)).map(|n| n as u32);
                RecapStory {
                    row: i as u32,
                    headline: story.headline,
                    line: story.line,
                    by: story.by.and_then(index),
                    picture: story.picture.and_then(|(line, file)| Some(RecapPicture { event: index(line)?, file: file as u32 })),
                }
            }).collect()
        }
        pub fn recap_quotable(words: &str, least: i64) -> bool {
            front::quotable(words, usize::try_from(least.max(0)).unwrap_or(usize::MAX))
        }
        pub fn recap_sentences(words: &str) -> Vec<String> {
            front::sentences(words)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::json::Json;
    use crate::recaps::launcher::{RecapEvent, RecapFile};

    fn row(key: &str, i: usize) -> RecapCoverRow {
        RecapCoverRow {
            card: RecapCard {
                source: format!("inbox:chat:{i}"),
                network: "chat".into(),
                kind: "dm".into(),
                title: String::new(),
                place: String::new(),
                known: true,
                pinned: false,
                photo: None,
                at: 9000,
                snippet: String::new(),
                unread: 0,
                mentioned: false,
                count: 12 - i as u32,
                lines: vec![],
                opens: key.into(),
                summary: Some(format!("Summary {i}")),
            },
            contacts: None,
        }
    }

    #[test]
    fn the_lead_and_the_contacts_match_the_app() {
        let answers = Json::read(include_str!("../../vectors/recaps_cover_v1.json")).unwrap();
        let rows = || ["lead", "", "same", "same", "four", "five", "six", "seven", "eight"].iter().enumerate().map(|(i, key)| row(key, i)).collect();
        for case in answers.get("rank").unwrap().list().unwrap() {
            let [lead, most, order] = case.list().unwrap() else { panic!() };
            let page = recap_front(rows(), 9000, lead.str(), most.int());
            assert_eq!(page.len(), order.list().unwrap().len());
            for (story, expected) in page.iter().zip(order.list().unwrap()) {
                assert_eq!(Some(i64::from(story.row)), expected.int());
                assert_eq!(story.headline, format!("Summary {}", story.row));
                assert_eq!(story.by, None);
            }
        }
        assert_eq!(recap_front(rows(), 9000, None, None).len(), 7);
        let shown = |row| !recap_front(vec![row], 9000, None, None).is_empty();
        for case in answers.get("people").unwrap().list().unwrap() {
            let [name, business, known] = case.list().unwrap() else { panic!() };
            let mut card = row("text:1", 0);
            card.contacts = Some(vec![RecapCoverContact { named: name.bool().unwrap(), business: business.bool().unwrap() }]);
            assert_eq!(shown(card), known.bool().unwrap());
        }
        for case in answers.get("linked").unwrap().list().unwrap() {
            let [stranger, known] = case.list().unwrap() else { panic!() };
            let mut card = row("net:one", 0);
            card.card.known = !stranger.bool().unwrap();
            assert_eq!(shown(card), known.bool().unwrap());
        }
        let mut card = row("text:2", 0);
        card.contacts = Some(vec![]);
        assert!(!shown(card));
    }

    #[test]
    fn repeated_messages_point_to_the_exact_caption_and_asset() {
        let mut card = row("space:one", 0);
        card.card.summary = None;
        let event = || RecapEvent {
            id: None,
            at: 9000,
            mine: false,
            who: "Zoe".into(),
            text: "The cabin is ours from Friday".into(),
            bare: false,
            tagged: false,
            reply: None,
            thread: None,
            room: None,
            space: String::new(),
            files: [false, true].into_iter().map(|drawn| RecapFile { kind: "photo".into(), name: "a".into(), drawn }).collect(),
        };
        card.card.lines = vec![event(), event()];
        let page = recap_front(vec![card], 9000, None, None);
        assert_eq!(page[0].by, Some(1));
        let picture = page[0].picture.as_ref().unwrap();
        assert_eq!((picture.event, picture.file), (1, 1));
    }
}
