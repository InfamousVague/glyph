//! Read-only projections of the day's cards. A message in a plot is a (card key, line index), so a
//! synthetic line and two lines with the same message id in different rooms stay distinguishable.
use super::super::day::{Card, Chat, File, Line, Of};
use super::super::{
    front,
    layout::Layout,
    shown::{self, Filter, Item},
};
use crate::json::Json;
use crate::linked::{flag, whole, word};
use crate::{calls, json, wire};
use std::collections::HashMap;

pub(super) fn words(it: &Json, k: &str) -> String {
    word(it.get(k))
}
pub(super) fn number(it: &Json, k: &str) -> i64 {
    whole(it.get(k)).unwrap_or_default()
}
pub(super) fn count(it: &Json, k: &str) -> usize {
    number(it, k).max(0) as usize
}
pub(super) fn rows<'a>(it: &'a Json, k: &str) -> &'a [Json] {
    it.get(k).and_then(Json::list).unwrap_or_default()
}
pub(super) fn pair(it: &Json) -> Option<(String, String)> {
    let [a, b] = it.list()? else { return None };
    Some((a.str()?.into(), b.str()?.into()))
}
fn line(it: &Json) -> Line {
    Line {
        id: it.get_text("id"),
        at: number(it, "at"),
        mine: flag(it.get("mine")),
        who: words(it, "who"),
        text: words(it, "text"),
        bare: flag(it.get("bare")),
        tagged: flag(it.get("tagged")),
        reply_to: it.get_text("replyTo"),
        thread: it.get_text("thread"),
        space: it.get("space").and_then(pair),
        files: rows(it, "files").iter().map(|f| File { kind: words(f, "kind"), name: words(f, "name"), drawn: flag(f.get("drawn")) }).collect(),
    }
}

fn kind(c: &Card) -> &'static str {
    match c.chat.of {
        Of::Dm => "dm",
        Of::Chat => "chat",
        Of::Circle => "circle",
    }
}

/// A card carries only the fields of the day's read model. Links to host objects stay on the host.
pub(super) fn cards(items: &[Json]) -> Vec<Card> {
    items
        .iter()
        .filter_map(|it| {
            if ["hidden", "blocked", "archived", "muted", "snoozed", "left"].iter().any(|k| flag(it.get(k))) {
                return None;
            }
            let source = it.get_text("source")?;
            let of = match it.get_str("kind") {
                Some("dm") => Of::Dm,
                Some("circle") => Of::Circle,
                _ => Of::Chat,
            };
            let last = number(it, "last");
            let unread = count(it, "unread");
            let chat = Chat {
                source: source.clone(),
                network: words(it, "network"),
                of,
                title: words(it, "title"),
                place: words(it, "place"),
                known: flag(it.get("known")),
                pinned: flag(it.get("pinned")),
                photo: it.get_text("photo"),
                at: last,
                row: it.get("row").filter(|row| row.map().is_some()).map(line),
                unread,
                mentions: count(it, "mentions"),
            };
            let lines: Vec<_> = rows(it, "lines").iter().map(line).collect();
            Some(Card {
                chat,
                thread: it.get_text("thread"),
                count: count(it, "count").max(lines.len()),
                lines,
                unread,
                mentioned: flag(it.get("mentioned")),
                mention: it.get("mention").filter(|v| v.map().is_some()).map(line),
                last,
                opens: it.get_text("opens").unwrap_or(source),
                newest: it.get_text("newest"),
            })
        })
        .collect()
}

wire! {
    pub struct DashboardSelection {
        pub source: Option<String>,
        pub unread_only: bool,
        pub picked: Option<String>,
        pub missed: bool,
        pub browse_mentions: bool,
    }
    pub struct DashboardThreads {
        pub all: Vec<String>,
        pub inbox_all: Vec<String>,
        pub inbox_unread: Vec<String>,
        pub visible: Vec<String>,
        pub unread: Vec<String>,
        pub selected: Option<String>,
        pub queue: Vec<String>,
        pub inbox: Vec<String>,
        pub mentions: i32,
        pub only_mentions: bool,
    }
}

fn choose(day: &[Card], layout: &Layout, selection: &DashboardSelection, now: i64, names: &HashMap<String, String>) -> DashboardThreads {
    let key = |card: &Card| names.get(&card.key()).cloned().unwrap_or_else(|| card.key());
    let scope = |slot: &str| {
        let options = layout.options(slot);
        let filter = Filter::new(&options, now);
        day.iter().filter(|it| selection.source.as_deref().is_none_or(|wanted| kind(it) == wanted) && filter.takes(it)).collect::<Vec<_>>()
    };
    let scope_brief = scope("brief");
    let visible: Vec<_> = scope_brief.iter().copied().filter(|it| !selection.unread_only || it.missed()).collect();
    let unread: Vec<_> = scope_brief.iter().copied().filter(|it| it.missed()).collect();
    let selected =
        visible.iter().find(|it| selection.picked.as_ref() == Some(&key(it)) && it.missed() == selection.missed).or_else(|| unread.first()).copied();
    let missed = selected.is_none_or(Card::missed);
    let all = scope_brief.iter().copied().map(key).collect();
    let queue = scope_brief.into_iter().filter(|c| c.missed() == missed).map(key).collect();
    let inbox = scope("mentions");
    let inbox_all = inbox.iter().copied().map(key).collect();
    let inbox_unread = inbox.iter().copied().filter(|it| it.missed()).map(key).collect();
    let mentions = inbox.iter().filter(|c| c.missed() && c.mentioned).count() as i32;
    let only_mentions = mentions > 0 && !selection.browse_mentions;
    let inbox =
        inbox.into_iter().filter(|c| if only_mentions { c.missed() && c.mentioned } else { !selection.unread_only || c.missed() }).map(key).collect();
    DashboardThreads {
        all,
        inbox_all,
        inbox_unread,
        visible: visible.into_iter().map(key).collect(),
        unread: unread.into_iter().map(key).collect(),
        selected: selected.map(key),
        queue,
        inbox,
        mentions,
        only_mentions,
    }
}

fn panel(data: &Json, day: &[Card], layout: &Layout, slot: &str, now: i64) -> Json {
    let options = layout.options(slot);
    let hours = if options.hours == 0 { 24 } else { options.hours };
    let filter = Filter::new(&options, now);
    let items = filter.of(day);
    let index: HashMap<_, _> = day.iter().flat_map(|c| c.lines.iter().enumerate().map(|(i, l)| (std::ptr::from_ref(l), i as i64))).collect();
    let item = |it: &Item| json!([it.card.key(), index[&std::ptr::from_ref(it.line)]]);
    let list = |items: &[Item]| Json::List(items.iter().map(item).collect());
    let groups = |groups: Vec<(String, Vec<Item>)>| Json::List(groups.into_iter().map(|(label, items)| json!([label, list(&items)])).collect());
    let taken = || day.iter().filter(|it| filter.takes(it));
    match slot {
        "frontPage" => {
            let eligible: Vec<_> = taken().cloned().collect();
            let sentence = |it: &Card| data.get("said")?.get_text(&it.key());
            let stories = front::page(&eligible, sentence, now, data.get_str("led").unwrap_or_default());
            Json::List(stories.into_iter().map(|s|{
                let position=|line:&Line|s.card.lines.iter().position(|one|std::ptr::eq(one,line)).map(|i|i as i64);
                json!({"key":s.card.key(),"headline":s.headline,"line":s.line,"by":s.by.and_then(position),"picture":s.picture.map(|(p,i)|json!([position(p),i as i64]))})
            }).collect())
        }
        "needsReply" => list(&shown::unanswered(&items)),
        "activity" => Json::List(shown::activity(&items, now, hours).into_iter().map(|n| Json::Int(n as i64)).collect()),
        "trending" => groups(shown::topics(&items, 20)),
        "seatingChart" => groups(shown::top(&items)),
        "linkEchoes" => groups(shown::links(&items)),
        "contextZoom" => list(&shown::around(&shown::mentions(&items), count(data, "radius").min(100))),
        "buriedMentions" => {
            Json::List(shown::mentions(&items).into_iter().map(|m| json!({"line":item(&m.chat[m.after]),"after":m.after as i64})).collect())
        }
        "handoffs" => Json::List(shown::across(&items, |it| data.get("contacts")?.get_text(&it.key())).iter().map(|x| list(x)).collect()),
        "replyBranches" => Json::List(
            shown::trees(&items)
                .into_iter()
                .map(|tree| json!({"root":item(&tree.root),"branches":tree.branches.iter().map(|b|list(b)).collect::<Vec<_>>()}))
                .collect(),
        ),
        "topicTides" => Json::List(
            shown::tides(&items, now, hours)
                .into_iter()
                .map(|(title, bins)| json!([title, bins.iter().map(|b| list(b)).collect::<Vec<_>>()]))
                .collect(),
        ),
        "decisions" => {
            let (candidates, text) = shown::decisions(&items);
            json!({"prompt":text,"rows":list(&shown::decided(&candidates,data.get_str("answer")))})
        }
        "followUps" => list(&items.into_iter().filter(|it| it.line.id.is_some()).collect::<Vec<_>>()),
        "favorites" => Json::from(taken().filter(|it| !options.sources.is_empty() || it.chat.pinned).map(Card::key).collect::<Vec<_>>()),
        "dms" | "circles" | "chats" | "recent" | "missed" | "brief" | "mentions" | "unread" => Json::from(
            taken()
                .filter(|c| match slot {
                    "dms" => c.chat.of == Of::Dm,
                    "circles" => c.chat.of == Of::Circle,
                    "chats" => c.chat.of == Of::Chat,
                    "missed" => c.missed(),
                    _ => true,
                })
                .map(Card::key)
                .collect::<Vec<_>>(),
        ),
        _ => list(&items),
    }
}

calls! {
    now {
        /// The queues to read and mark. For this call thread is the host’s local key for the card, independent of its source filter.
        pub fn dashboard_threads(day: &str, layout: &str, selection: DashboardSelection, now: i64) -> Option<DashboardThreads> {
            let input=Json::read(day)?;
            let mut names = HashMap::new();
            let cards = cards(input.list()?);
            for card in &cards {
                if let Some(alias)=card.thread.as_deref() {
                    names.insert(card.key(),alias.to_string());
                }
            }
            Some(choose(&cards, &Layout::read(layout)?, &selection, now.max(0), &names))
        }
    }
    aside {
        /// One or more panels over the same read of day, with optional said, contacts, led, radius and answer.
        pub fn dashboard_panels(data: &str, layout: &str, slots: Vec<&str>, now: i64) -> Option<String> {
            let data = Json::read(data)?;
            let cards = cards(rows(&data, "day"));
            let layout = Layout::read(layout)?;
            let mut result = crate::json::Map::default();
            for slot in slots {
                if layout.0.iter().any(|it| it.key == slot) {
                    result.set(slot, panel(&data, &cards, &layout, slot, now.max(0)));
                }
            }
            Some(Json::Map(result).to_string())
        }
    }
}
