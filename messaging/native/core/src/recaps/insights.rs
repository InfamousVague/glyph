//! The dashboard keeps the original events for navigation. The core only returns positions in that exact list,
//! including for repeated IDs, for events without IDs, and for an arbitrary subset of an earlier timeline.
use super::asked;
use super::day::{Card, Chat, Line, Of};
use super::launcher::RecapEvent;
use super::layout::Options;
use super::pages::RecapTileOptions;
use super::shown::{self, Filter, Item};
use crate::time::HOUR;
use crate::{calls, wire};
use std::collections::HashMap;

wire! {
    /// A message on a device's dashboard. Both dates are microseconds so a partial millisecond can cross a boundary.
    pub struct RecapItem {
        pub key: String,
        pub source: String,
        pub network: String,
        pub kind: String,
        pub title: String,
        pub last: i64,
        pub mentioned: bool,
        pub has_mention: bool,
        pub named: bool,
        pub last_reply: bool,
        pub event: RecapEvent,
    }
    pub struct RecapInsightWindow {
        pub plain: bool,
        pub since: Option<i64>,
    }
    pub struct RecapTimeline {
        pub rows: Vec<u32>,
        pub until: Option<i64>,
    }
    pub struct RecapInsightTopic {
        pub name: String,
        pub rows: Vec<u32>,
    }
}

fn chat(source: String, network: String, at: i64, title: String, kind: &str) -> Chat {
    let of = match kind {
        "dm" => Of::Dm,
        "circle" => Of::Circle,
        _ => Of::Chat,
    };
    Chat { source, network, at, title, of, pinned: false, known: true, place: String::new(), photo: None, row: None, unread: 0, mentions: 0 }
}

/// One card per position. Group by the opened chat for replies and by the public source for filtering and links.
pub(super) fn cards(rows: Vec<RecapItem>, by_room: bool) -> Vec<Card> {
    rows.into_iter()
        .map(|row| {
            let source = if by_room { row.key } else { row.source };
            let mut card = Card::quiet(chat(source, row.network, row.last, row.title, &row.kind));
            let mut line = Line::from(row.event);
            line.tagged |= row.named;
            // A provider may have only a count. A message can then stand for the missing mention only if it is
            // the last line in the card's original reply space, even when a filter left that space out.
            card.mentioned = row.mentioned && !row.has_mention && row.last_reply;
            if let Some((room, _)) = &line.space {
                card.opens = format!("space:{room}");
            }
            card.lines.push(line);
            card
        })
        .collect()
}

pub(super) fn items(cards: &[Card]) -> Vec<Item<'_>> {
    cards.iter().map(|card| Item { card, line: &card.lines[0] }).collect()
}

pub(super) fn indexes(items: &[Item<'_>]) -> impl Fn(&Item<'_>) -> u32 + use<> {
    let positions: HashMap<_, _> = items.iter().enumerate().map(|(i, it)| (std::ptr::from_ref(it.line), i as u32)).collect();
    move |it| positions[&std::ptr::from_ref(it.line)]
}

fn options(o: RecapTileOptions) -> Options {
    Options {
        // Filter compares dates by subtracting hours * HOUR milliseconds. Use the same scale as each event.
        hours: o.hours * 1000,
        sources: o.sources.into_iter().collect(),
        networks: o.networks.into_iter().collect(),
        people: o.people,
        keywords: o.keywords,
        exclude: o.exclude,
        ..Options::default()
    }
}

calls! {
    now {
        pub fn recap_insight_terms(text: &str) -> Vec<String> {
            shown::terms(text)
        }
        pub fn recap_insight_window(tile: RecapTileOptions, now: i64) -> RecapInsightWindow {
            let options = options(tile);
            let since = (options.hours > 0).then(|| now - options.hours * HOUR);
            let plain = since.is_none() && options.sources.is_empty() && options.networks.is_empty()
                && [&options.people, &options.keywords, &options.exclude].iter().all(|s| shown::terms(s).is_empty());
            RecapInsightWindow { plain, since }
        }
        /// A clock moved back may let in older messages. Moving forward only loses the first item after its date.
        pub fn recap_insight_reuse(since: Option<i64>, previous: Option<i64>, until: Option<i64>) -> bool {
            since.is_none_or(|now| previous.is_some_and(|was| now >= was) && until.is_none_or(|end| now <= end))
        }
        pub fn recap_insight_accepts(tile: RecapTileOptions, now: i64, source: String, network: String, last: i64) -> bool {
            Filter::new(&options(tile), now).takes(&Card::quiet(chat(source, network, last, String::new(), "")))
        }
        pub fn recap_insight_matches(tile: RecapTileOptions, now: i64, row: RecapItem) -> bool {
            let day = cards(vec![row], false);
            Filter::new(&options(tile), now).matches(items(&day)[0])
        }
        pub fn recap_timeline(tile: RecapTileOptions, now: i64, rows: Vec<RecapItem>) -> RecapTimeline {
            let day = cards(rows, false);
            let index = indexes(&items(&day));
            let tile = options(tile);
            let kept = Filter::new(&tile, now).of(&day);
            let until = if tile.hours > 0 { kept.iter().map(|it| it.line.at.min(it.card.last)).min() } else { None };
            RecapTimeline { rows: kept.iter().map(index).collect(), until }
        }
        pub fn recap_unanswered(rows: Vec<RecapItem>) -> Vec<u32> {
            let day = cards(rows, true);
            let all = items(&day);
            shown::unanswered(&all).iter().map(indexes(&all)).collect()
        }
        pub fn recap_insight_topics(rows: Vec<RecapItem>, limit: Option<u32>) -> Vec<RecapInsightTopic> {
            let day = cards(rows, false);
            let all = items(&day);
            let index = indexes(&all);
            shown::topics(&all, limit.map_or(usize::MAX, |n| n as usize))
                .into_iter().map(|(name, group)| RecapInsightTopic { name, rows: group.iter().map(&index).collect() }).collect()
        }
        pub fn recap_insight_buckets(rows: Vec<RecapItem>, now: i64, hours: i64) -> Vec<u32> {
            // Duration.inMilliseconds truncates the difference, not the two ends separately.
            let mut day = cards(rows, false);
            for card in &mut day {
                let at = &mut card.lines[0].at;
                *at = at.saturating_sub(now) / 1000;
            }
            shown::activity(&items(&day), 0, hours).into_iter().map(|n| n as u32).collect()
        }
        /// A model may select existing messages only. On a malformed answer the original words decide.
        pub fn recap_insight_actions(response: Option<&str>, words: Vec<&str>) -> Vec<u32> {
            response.and_then(|text| asked::picks(text, words.len()))
                .unwrap_or_else(|| (0..words.len()).filter(|&i| asked::commits(words[i])).collect())
                .into_iter().map(|i| i as u32).collect()
        }
    }
}

#[cfg(test)]
pub(super) fn sample(source: &str, at: i64, text: &str) -> RecapItem {
    RecapItem {
        key: source.into(),
        source: source.into(),
        network: "text".into(),
        kind: "dm".into(),
        title: source.into(),
        last: at,
        mentioned: false,
        has_mention: false,
        named: false,
        last_reply: true,
        event: RecapEvent {
            id: None,
            at,
            mine: false,
            who: "Jo".into(),
            text: text.into(),
            bare: false,
            tagged: false,
            reply: None,
            thread: None,
            files: vec![],
            room: None,
            space: String::new(),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::json::Json;

    fn recorded(data: &Json) -> RecapItem {
        let r = data.list().unwrap();
        let text = |i: usize| r[i].str().unwrap().to_owned();
        let flag = |i: usize| r[i].bool().unwrap();
        let mut row = sample(&text(1), r[10].int().unwrap(), &text(13));
        row.key = text(0);
        row.network = text(2);
        row.kind = text(3);
        row.title = text(4);
        row.last = r[5].int().unwrap();
        row.mentioned = flag(6);
        row.has_mention = flag(7);
        row.named = flag(8);
        row.last_reply = flag(9);
        row.event.mine = flag(11);
        row.event.who = text(12);
        row.event.tagged = flag(14);
        row.event.room = r[15].str().map(str::to_owned);
        row.event.space = text(16);
        row
    }

    fn numbers(row: &Json) -> Vec<u32> {
        row.list().unwrap().iter().map(|it| it.int().unwrap() as u32).collect()
    }

    #[test]
    fn dashboard_returns_the_same_original_events_as_dart() {
        let data = Json::read(include_str!("../../vectors/recaps_insights_v1.json")).unwrap();
        let now = data.get("now").unwrap().int().unwrap();
        let list = |name| data.get(name).unwrap().list().unwrap();
        let rows: Vec<_> = list("rows").iter().map(recorded).collect();
        for filter in list("filters") {
            let [hours, sources, networks, people, keywords, exclude, order, accepted, matches] = filter.list().unwrap() else { panic!() };
            let strings = |values: &Json| values.list().unwrap().iter().map(|s| s.str().unwrap().to_owned()).collect::<Vec<_>>();
            let tile = RecapTileOptions {
                title: String::new(),
                hours: hours.int().unwrap(),
                density: String::new(),
                tone: String::new(),
                media: String::new(),
                sources: strings(sources),
                networks: strings(networks),
                people: people.str().unwrap().into(),
                keywords: keywords.str().unwrap().into(),
                exclude: exclude.str().unwrap().into(),
            };
            let timeline = recap_timeline(tile.clone(), now, rows.clone());
            assert_eq!(timeline.rows, numbers(order));
            let mut seen = std::collections::HashSet::new();
            let takes: Vec<_> = rows
                .iter()
                .filter(|r| seen.insert(&r.key))
                .map(|r| recap_insight_accepts(tile.clone(), now, r.source.clone(), r.network.clone(), r.last))
                .collect();
            assert_eq!(Json::from(takes), *accepted);
            let pass: Vec<_> = rows.iter().map(|r| recap_insight_matches(tile.clone(), now, r.clone())).collect();
            assert_eq!(Json::from(pass), *matches);
            let window = recap_insight_window(tile, now);
            if let Some(start) = window.since {
                assert!(!recap_insight_reuse(Some(start - 1), Some(start), timeline.until));
                if let Some(end) = timeline.until {
                    assert!(recap_insight_reuse(Some(end), Some(start), Some(end)));
                    assert!(!recap_insight_reuse(Some(end + 1), Some(start), Some(end)));
                }
            }
        }
        let order = numbers(&list("filters")[0].list().unwrap()[6]);
        let ordered: Vec<_> = order.iter().map(|&i| rows[i as usize].clone()).collect();
        let original = |ids: Vec<u32>| ids.into_iter().map(|i| order[i as usize]).collect::<Vec<_>>();
        assert_eq!(original(recap_unanswered(ordered.clone())), numbers(data.get("waiting").unwrap()));
        let topics = recap_insight_topics(ordered.clone(), None);
        assert_eq!(topics.len(), list("topics").len());
        for (topic, want) in topics.into_iter().zip(list("topics")) {
            let [name, ids] = want.list().unwrap() else { panic!() };
            assert_eq!(topic.name, name.str().unwrap());
            assert_eq!(original(topic.rows), numbers(ids));
        }
        for want in list("activity") {
            let [hours, counts] = want.list().unwrap() else { panic!() };
            assert_eq!(recap_insight_buckets(ordered.clone(), now, hours.int().unwrap()), numbers(counts));
        }
        for want in list("actions") {
            let [answer, ids] = want.list().unwrap() else { panic!() };
            let words = ordered.iter().map(|it| it.event.text.as_str()).collect();
            assert_eq!(recap_insight_actions(answer.str(), words), numbers(ids));
        }
    }
}
