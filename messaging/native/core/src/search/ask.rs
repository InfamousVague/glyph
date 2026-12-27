//! What is asked as someone types, from the letters to an answer. It goes through some thousands of messages a turn, so that
//! nothing else has to wait, and one that is asked meanwhile takes its place.
use super::index::{Found, Look, Wanted};
use super::query::{FIXED, Field, Filter, Today, Typed, folded, has_operator, words};
use super::rows::{Asked, Hit, Matching, SearchRow, first};
use super::saved::{Library, Spec, Target};
use super::sources::{self, know, show, target};
use super::{Search, SearchAnswer, SearchAsk, SearchEffect, SearchKind, SearchUnsure, SearchValue, changed, rules};
use crate::running::Core;
use crate::text::units;
use crate::time::DAY;
use std::collections::{HashMap, HashSet};

/// How many are shown at most.
pub const MOST: usize = 60;
/// The most a saved search does something to at once.
pub const MOST_AT_ONCE: usize = 5000;
/// How many messages are looked at in a turn.
pub const SOME: usize = 8000;
const MONTH: i64 = 30 * DAY;

const LOOK: &str = "search: look";

pub struct Ask {
    number: u32,
    pub spec: Spec,
    /// The place it looks in, by the app's name.
    pub scope: Option<String>,
    only: Option<SearchEffect>,
    picking: Option<Field>,
    needle: String,
    trying: Option<String>,
    /// Whether what was found before stays until everything is here.
    again: bool,
    /// How many rows were given, how many of them answer, and the best.
    given: u32,
    answer: usize,
    rows: Vec<Hit<'static>>,
    look: Option<Look>,
    /// What was shown last, and what a saved search that is tried would do something to.
    shown: Vec<Found>,
    targets: Vec<(Found, Target)>,
}

impl Ask {
    pub fn is_looking(&self) -> bool {
        self.look.is_some()
    }
    pub fn is_patient(&self) -> bool {
        self.again
    }
    /// Whether it is about what the library has, which may be older than the last messages of a chat.
    pub fn is_of_kept(&self) -> bool {
        self.only.is_some()
            || self.picking == Some(Field::Tag)
            || self.spec.filters.iter().any(|it| it.field == Field::Tag && it.id.starts_with("own:"))
    }
}

impl Search {
    /// The values there are of a field whatever is found, and those of every field.
    fn fixed(&self) -> impl Iterator<Item = Filter> {
        let fixed = FIXED.iter().map(|(field, id, label)| Filter::new(*field, id, label));
        fixed.chain(self.library.labels().into_iter().map(Filter::own_tag))
    }
    fn values(&mut self) -> Vec<Filter> {
        self.fixed().collect::<Vec<_>>().into_iter().chain(self.index.values()).collect()
    }
}

pub fn begin(core: &mut Core, number: u32, ask: SearchAsk) {
    let blocked = std::mem::take(&mut core.search.blocked);
    sources::block(core, blocked);
    let search = &mut *core.search;
    let (mut scope, mut picking, mut needle) = (ask.spec.scope.clone(), ask.picking, folded(units::trim(ask.needle)));
    let mut spec = search.spec(ask.spec);
    let tried = ask.trying.and_then(|name| search.library.find(name));
    if let Some(it) = tried {
        spec = it.spec.clone();
        scope = spec.scope.as_deref().and_then(|id| Some(search.place_of(id)?.name.clone()));
    } else if picking.is_none() && has_operator(&spec.text) {
        let read = Typed::read(&spec.text, &search.values());
        spec.text = read.text;
        read.filters.into_iter().for_each(|it| spec.narrow(it));
        if let Some((field, start)) = read.unfinished {
            (picking, needle) = (Some(field), start);
        }
    }
    let is_narrowed = scope.is_some() || !spec.filters.is_empty() || ask.only.is_some() || picking.is_some() || ask.trying.is_some();
    let text = folded(units::trim(&spec.text));
    let asked = Asked::new(&text, words(&text));
    let rows = ask.rows.iter().enumerate().filter(|_| !is_narrowed).filter_map(|(place, row)| asked.hit(Matching::Ranked, place, row));
    let (answer, rows) = first(rows.collect(), Matching::Ranked, MOST);
    let rows = rows.into_iter().map(Hit::own).collect();
    let (given, trying) = (ask.rows.len() as u32, ask.trying.map(Into::into));
    let (look, shown, targets) = (None, Vec::new(), Vec::new());
    search.ask =
        Some(Ask { number, spec, scope, only: ask.only, picking, needle, trying, again: ask.again, given, answer, rows, look, shown, targets });
    if rules::want(core) || !ask.again {
        look_again(core);
    }
    rules::read_on(core);
}

/// What a search asks for. One that is saved takes no more than may be kept, and goes no further back in the core's own
/// chats than a month, unless it says so.
pub fn wanted<'a>(core: &'a Core, spec: &'a Spec, is_saved: bool) -> Wanted<'a> {
    let is_near = is_saved && !spec.is_deep && spec.scope.is_none();
    Wanted {
        text: &spec.text,
        filters: &spec.filters,
        scope: spec.scope.as_deref(),
        kind: spec.kind,
        after: None,
        own_after: is_near.then_some(core.now - MONTH),
        is_for_keeping: is_saved,
        among: None,
        blocked: &core.search.blocked,
    }
}

/// Looks for what is asked, or again, as something is another now.
pub fn look_again(core: &mut Core) {
    let Some(ask) = &core.search.ask else { return };
    let (index, library, today) = (&core.search.index, &core.search.library, core.search.today(core.now));
    let among = ask.only.map(|it| library.all(it));
    let is_tried = ask.trying.is_some();
    let wanted = Wanted { is_for_keeping: is_tried || among.is_some(), among: among.as_ref(), ..wanted(core, &ask.spec, is_tried) };
    let look = match ask.picking {
        Some(field) => index.count(wanted, field, library, &today),
        None => index.find(wanted, library, &today, if is_tried { MOST_AT_ONCE } else { MOST }),
    };
    core.search.ask.as_mut().expect("it is there").look = Some(look);
    look_on(core);
}
fn look_on(core: &mut Core) {
    let Some(mut look) = core.search.ask.as_mut().and_then(|it| it.look.take()) else { return };
    if core.search.index.go_on(&mut look, SOME) {
        core.not_later(LOOK);
        answer(core, look);
        return rules::run_on(core);
    }
    core.search.ask.as_mut().expect("it is there").look = Some(look);
    core.later(LOOK, 1, look_on);
}

fn answer(core: &mut Core, look: Look) {
    let Some(mut ask) = core.search.ask.take() else { return };
    let mut answer = SearchAnswer {
        ask: ask.number,
        text: ask.spec.text.clone(),
        filters: ask.spec.filters.clone(),
        picking: ask.picking,
        places: Vec::new(),
        hits: Vec::new(),
        total: 0,
        others: 0,
        values: Vec::new(),
        unsure: Vec::new(),
        whole: rules::is_whole(core, &ask),
        failed: rules::is_failed(core, &ask),
    };
    ask.shown.clear();
    match ask.picking {
        Some(field) => count(core, &ask, field, look, &mut answer),
        None if ask.trying.is_some() => try_out(core, &mut ask, look, &mut answer),
        None => {
            let (total, found) = look.found();
            let group = |it: &Found| if it.is_file { SearchKind::Files } else { SearchKind::Messages };
            let hits = found.iter().zip(ask.given..).map(|(it, place)| Hit::new(place, it.score, group(it), it.at, &it.said));
            let hits = ask.rows.iter().cloned().chain(hits).collect();
            answer.total = (ask.answer + total) as u32;
            for hit in first(hits, Matching::Ranked, MOST).1 {
                match hit.place.checked_sub(ask.given) {
                    None => answer.places.push(hit.place),
                    Some(at) => put(core, &mut ask, &found[at as usize], &mut answer),
                }
            }
        }
    }
    (core.search.ask, core.search.answer, core.search.is_answer_news) = (Some(ask), Some(answer), true);
}

/// Shows what was found, where it is still there.
fn put(core: &mut Core, ask: &mut Ask, found: &Found, answer: &mut SearchAnswer) {
    if let Some(hit) = show(core, found) {
        answer.places.push(ask.given + answer.hits.len() as u32);
        answer.hits.push(hit);
        ask.shown.push(found.clone());
    }
}

/// What a saved search would do something to.
fn try_out(core: &mut Core, ask: &mut Ask, look: Look, answer: &mut SearchAnswer) {
    ask.targets.clear();
    let Some(effect) = ask.trying.as_deref().and_then(|name| core.search.library.find(name)?.effect) else { return };
    for found in look.found().1 {
        let Some(it) = target(core, &found) else { continue };
        if core.search.library.is_open_to(&it.id, effect) {
            ask.targets.push((found, it));
        } else {
            answer.others += 1;
        }
    }
    answer.total = ask.targets.len() as u32;
    let is_wanted = |it: &&Found| it.said.contains(&ask.needle) || folded(&it.name).contains(&ask.needle);
    let shown: Vec<_> = ask.targets.iter().map(|it| &it.0).filter(is_wanted).take(MOST).cloned().collect();
    shown.iter().for_each(|it| put(core, ask, it, answer));
}

/// The values of a field, with how much would be found with each.
fn count(core: &mut Core, ask: &Ask, field: Field, look: Look, answer: &mut SearchAnswer) {
    let counts: HashMap<_, _> = look.counts().into_iter().map(|it| (it.id.clone(), it)).collect();
    let is_chosen = |it: &Filter| ask.spec.filters.iter().any(|chosen| chosen.is(it));
    let found = counts.values().map(|it| Filter::new(field, &it.id, &it.label));
    let mut seen = HashSet::new();
    let all = core.search.fixed().chain(found).chain(ask.spec.filters.iter().cloned());
    let values: Vec<_> = all.filter(|it| it.field == field && seen.insert(it.id.clone())).map(|it| (folded(&it.label), it)).collect();
    let row = |(text, it): &'_ (String, Filter)| {
        let (group, at) = ((!is_chosen(it)).into(), counts.get(&it.id).map_or(0, |it| it.count as i64));
        Asked::new(&ask.needle, []).hit(Matching::Choices, 0, &SearchRow { group, at, title: &it.label, text, about: &it.id }).map(Hit::own)
    };
    let hits = values.iter().zip(0..).filter_map(|(it, place)| Some(Hit { place, ..row(it)? })).collect();
    let (total, best) = first(hits, Matching::Choices, MOST);
    answer.total = total as u32;
    for filter in best.into_iter().map(|it| values[it.place as usize].1.clone()) {
        let count = counts.get(&filter.id);
        let newest = count.map_or(&[][..], |it| &it.newest).iter().filter_map(|it| show(core, it)).collect();
        let (count, place) = count.map_or((0, String::new()), |it| (it.count as u32, it.place.clone()));
        answer.values.push(SearchValue { filter, count, place, newest });
    }
    if field == Field::From && ask.scope.is_none() && ask.only.is_none() {
        let is_wanted = |it: &Filter| !counts.contains_key(&it.id) && folded(&it.label).contains(&ask.needle);
        let unsure = core.search.places.values().filter_map(|at| Some(SearchUnsure { place: at.name.clone(), filter: at.unsure()? }));
        let mut unsure: Vec<_> = unsure.filter(|it| is_wanted(&it.filter)).collect();
        unsure.sort_unstable_by(|a, b| units::order(&a.filter.label, &b.filter.label));
        unsure.truncate(MOST.saturating_sub(total));
        answer.unsure = unsure;
    }
}

/// Does what the saved search that is tried does.
pub fn apply(core: &mut Core) -> u32 {
    let today = core.search.today(core.now);
    let search = &mut *core.search;
    let Some(ask) = &mut search.ask else { return 0 };
    let (found, targets): (Vec<_>, Vec<_>) = std::mem::take(&mut ask.targets).into_iter().unzip();
    let effect = ask.trying.as_deref().and_then(|name| search.library.find(name)?.effect);
    let count = effect.map_or(0, |effect| search.library.apply(effect, &targets, &today));
    know(search, &found, &targets);
    changed(core);
    count as u32
}

/// Does something with what is shown at a place, as the library takes it.
pub fn with(core: &mut Core, place: &str, key: &str, what: impl FnOnce(&mut Library, &Target, &Today)) {
    let search = &*core.search;
    let shown = search.ask.iter().flat_map(|it| &it.shown);
    let Some(found) = shown.filter(|it| it.place == place).find(|it| search.index.key_of(it) == key).cloned() else { return };
    let Some(it) = target(core, &found) else { return };
    let today = core.search.today(core.now);
    what(&mut core.search.library, &it, &today);
    know(&mut core.search, &[found], &[it]);
    changed(core);
}
