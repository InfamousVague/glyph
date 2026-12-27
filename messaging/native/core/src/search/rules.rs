//! When something is done without being asked for: what the app has is asked for as a search needs it, messages from before
//! are read, and the searches that run on their own do so, with nobody searching too.
use super::ask::{Ask, MOST_AT_ONCE, SOME, look_again, wanted};
use super::index::{Look, Wanted};
use super::saved::Trigger;
use super::shelf::Source;
use super::sources::{self, hand, know, target};
use super::{Search, SearchKind, changed};
use crate::running::{Core, search_due, search_fill, search_thread};
use std::collections::HashMap;

const NEWS: &str = "search: news";
const READ: &str = "search: read";
const DUE: &str = "search: due";
const RUN: &str = "search: run";
const HANDED: &str = "search: handed";

/// How soon after something changed it is asked for: while someone searches, and for the searches that run on their own.
const SOON: i64 = 300;
const LATER: i64 = 450;
/// How soon what was handed over is looked through, while more of it comes.
const SHORTLY: i64 = 100;
/// How many messages from before are read in a turn, and how long the app then has for other things: while someone waits for
/// them, and while nobody does. How often what was read so far is looked through.
const MANY: usize = 1000;
const FEW: usize = 300;
const PAUSE: i64 = 30;
const OFTEN: i64 = 300;

/// What was asked of the app, and how far it is with that.
#[derive(Default)]
pub struct Fill {
    /// Which time this is: an answer to an earlier one counts for nothing.
    number: u32,
    asked: Option<Needs>,
    is_here: bool,
    /// Whether the app has its whole list of chats.
    is_listed: bool,
    /// Whether anything changed since it was asked.
    is_old: bool,
    /// The chats that are read whole.
    threads: HashMap<String, Thread>,
    /// When what was read from before was last looked through.
    looked: i64,
}

/// What a search goes through that the app has: more of its chats, or of the one, and the person's own files.
#[derive(Clone, Default, PartialEq)]
struct Needs {
    deep: bool,
    scope: Option<String>,
    files: bool,
}

/// How far the app is with reading a chat whole.
#[derive(Clone, Copy, PartialEq)]
enum Thread {
    Asked,
    Here,
    /// It has something new.
    Old,
    Failed,
}

/// The searches that are to run now, and the one that is run.
#[derive(Default)]
pub struct Runs {
    left: Vec<String>,
    now: Option<(String, Look)>,
}

fn needs(search: &Search) -> Needs {
    let is_file = |kind| kind != SearchKind::Messages;
    let runs = search.library.searches.iter().any(|it| it.since.is_some() && is_file(it.spec.kind));
    match &search.ask {
        Some(ask) => Needs { deep: ask.spec.is_deep, scope: ask.scope.clone(), files: runs || ask.scope.is_none() && is_file(ask.spec.kind) },
        None => Needs { files: runs, ..Needs::default() },
    }
}

/// Has the app asked for what the search needs and is not here. Whether all of it is.
pub fn want(core: &mut Core) -> bool {
    let needs = needs(&core.search);
    if core.search.fill.asked.as_ref().is_none_or(|had| (had.deep, &had.scope) != (needs.deep, &needs.scope) || needs.files && !had.files) {
        fill(core, needs);
    }
    read_whole(core);
    let fill = &core.search.fill;
    fill.is_here && !fill.threads.values().any(|it| *it == Thread::Asked)
}

fn fill(core: &mut Core, needs: Needs) {
    let fill = &mut core.search.fill;
    fill.number += 1;
    (fill.is_here, fill.is_old) = (false, false);
    let (number, anew) = (fill.number, fill.asked.is_none());
    fill.asked = Some(needs.clone());
    let Needs { deep, scope, files } = needs;
    search_fill(core, anew, deep, scope.as_deref(), files, move |core, listed| {
        let fill = &mut core.search.fill;
        if fill.number != number {
            return;
        }
        (fill.is_here, fill.is_listed) = (true, listed == Some(true));
        if fill.is_old {
            news(core);
        }
        core.not_later(HANDED);
        read_whole(core);
        look_again(core);
        run(core);
    });
}

/// Has the app read the chat a search is narrowed to, or those with something that is kept, where they are its own.
fn read_whole(core: &mut Core) {
    let search = &*core.search;
    let Some(ask) = &search.ask else { return };
    let is_kept = ask.scope.is_none() && ask.is_of_kept();
    let kept = search.library.places().into_iter().filter(|_| is_kept).filter_map(|id| search.place_of(id));
    let places = ask.scope.iter().filter_map(|name| search.places.get(name)).chain(kept).filter(|it| it.is_elsewhere());
    let is_wanted = |name: &String| matches!(search.fill.threads.get(name), None | Some(Thread::Old));
    for name in places.map(|it| it.name.clone()).filter(is_wanted).collect::<Vec<_>>() {
        let was = core.search.fill.threads.insert(name.clone(), Thread::Asked);
        search_thread(core, &name.clone(), is_kept || was.is_some(), move |core, read| {
            let search = &mut *core.search;
            if search.fill.threads.get(&name) != Some(&Thread::Asked) {
                return;
            }
            let went = if read.is_some() { Thread::Here } else { Thread::Failed };
            hand(search, Source::Threads, &name, read.unwrap_or_default());
            search.fill.threads.insert(name, went);
            look_again(core);
        });
    }
}

/// The app handed over something new of a chat. Whoever searches sees it before the rest is here.
pub fn is_other(core: &mut Core, place: &str) {
    core.search.fill.threads.entry(place.into()).and_modify(|it| *it = Thread::Old);
    if core.search.ask.as_ref().is_some_and(|it| !it.is_patient()) && !core.is_later(HANDED) {
        core.later(HANDED, SHORTLY, look_again);
    }
}

pub fn is_whole(core: &Core, ask: &Ask) -> bool {
    let Search { fill, index, .. } = &*core.search;
    fill.is_here && !fill.threads.values().any(|it| *it == Thread::Asked) && index.is_read(ask.spec.scope.as_deref())
}
pub fn is_failed(core: &Core, ask: &Ask) -> bool {
    ask.scope.as_ref().is_some_and(|it| core.search.fill.threads.get(it) == Some(&Thread::Failed))
}

/// Lets go of what the app handed over, where no search runs on its own.
pub fn empty(search: &mut Search) {
    sources::let_go(search, Source::Threads);
    search.fill.threads.clear();
    if !search.library.runs() {
        sources::let_go(search, Source::Handed);
        search.fill = Fill { number: search.fill.number + 1, ..Fill::default() };
        search.runs = Runs::default();
    }
}

/// Something that is searched is another now. What the app has of it is asked for soon, where anyone or anything searches.
pub fn news(core: &mut Core) {
    let search = &*core.search;
    let runs = !search.rests && search.library.runs();
    if core.is_later(NEWS) || search.ask.is_none() && !runs {
        return;
    }
    core.later(NEWS, if search.ask.is_some() { SOON } else { LATER }, |core| {
        let filling = &mut core.search.fill;
        // News may come faster than all of it is handed over.
        filling.is_old = filling.asked.is_some() && !filling.is_here;
        if !filling.is_old {
            let needs = needs(&core.search);
            fill(core, needs);
        }
    });
}

/// Reads on in the messages from before.
pub fn read_on(core: &mut Core) {
    let search = &*core.search;
    if search.name.is_empty() || core.is_later(READ) || search.index.is_read(None) {
        return;
    }
    core.later(READ, if search.ask.is_some() { 1 } else { PAUSE }, |core| {
        let scope = core.search.ask.as_ref().map(|it| it.spec.scope.clone());
        let more = sources::read(core, scope.as_ref().and_then(Option::as_deref), if scope.is_some() { MANY } else { FEW });
        if scope.is_some() && (!more || core.now - core.search.fill.looked >= OFTEN) {
            core.search.fill.looked = core.now;
            look_again(core);
        }
        read_on(core);
    });
}

/// Sets the time for what is next to be done on its own.
pub fn plan(core: &mut Core) {
    core.not_later(DUE);
    let search = &*core.search;
    if search.rests || search.name.is_empty() {
        return;
    }
    let next = search.library.wake(core.now, &search.today(core.now));
    news(core);
    if let Some(at) = next {
        core.later(DUE, at - core.now, |core| {
            let now = core.now;
            match core.search.library.ring(now) {
                0 => plan(core),
                due => {
                    search_due(core, due as u32);
                    changed(core);
                }
            }
        });
    }
}

/// Runs the searches that are due.
fn run(core: &mut Core) {
    let (now, search) = (core.now, &mut *core.search);
    let (today, is_listed) = (search.today(now), search.fill.is_listed);
    let is_due = |it: &&super::saved::Saved| it.is_due(now, &today) && (is_listed || it.trigger == Trigger::Arrival);
    search.runs = Runs::default();
    if !search.rests {
        search.runs.left = search.library.searches.iter().filter(is_due).map(|it| it.name.clone()).collect();
    }
    run_on(core);
}

/// Goes on with them, once nobody waits for anything else.
pub fn run_on(core: &mut Core) {
    if core.search.ask.as_ref().is_some_and(Ask::is_looking) {
        return;
    }
    let runs = &mut core.search.runs;
    let Some((name, mut look)) = runs.now.take().or_else(|| begin(core)) else { return };
    if !core.search.index.go_on(&mut look, SOME) {
        core.search.runs.now = Some((name, look));
        return core.later(RUN, 1, run_on);
    }
    let found = look.found().1.into_iter().filter_map(|it| Some((target(core, &it)?, it)));
    let (targets, found): (Vec<_>, Vec<_>) = found.unzip();
    let (now, today) = (core.now, core.search.today(core.now));
    core.search.library.run(&name, &targets, now, &today);
    know(&mut core.search, &found, &targets);
    core.later(RUN, 1, run_on);
    changed(core);
}

fn begin(core: &mut Core) -> Option<(String, Look)> {
    let name = core.search.runs.left.pop()?;
    let search = &*core.search;
    let Some(it) = search.library.find(&name) else { return begin(core) };
    let after = it.since.filter(|_| it.trigger == Trigger::Arrival);
    let wanted = Wanted { after, ..wanted(core, &it.spec, true) };
    let look = search.index.find(wanted, &search.library, &search.today(core.now), MOST_AT_ONCE);
    Some((name, look))
}
