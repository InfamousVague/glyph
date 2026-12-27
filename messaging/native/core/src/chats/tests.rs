use super::*;
use crate::database::Database;
use crate::database::tests::{PAGES, ROOM};
use crate::friends::outside::Routes;
use crate::friends::{friends_begin, friends_forget};
use crate::running::tests::Device;
use serde::Deserialize;
use serde_json::{Value, json};
use std::cell::Cell;

/// How it goes to write the old form: well, or on a full disk, or it is the last thing the app does.
#[derive(Clone, Copy, PartialEq)]
enum OldForm {
    Fits,
    Not,
    EndsAll,
}
thread_local! {
    static OLD_FORM: Cell<OldForm> = const { Cell::new(OldForm::Fits) };
}
pub fn old_form_fits() -> std::io::Result<()> {
    if OLD_FORM.get() == OldForm::Not { Err(std::io::ErrorKind::StorageFull.into()) } else { Ok(()) }
}
pub fn old_form_is_there() {
    checkpoint("history-published");
    assert!(OLD_FORM.get() != OldForm::EndsAll, "the app ends");
}

// The opt-in macOS upgrade drill stops a single test worker here. With
// no worker armed these checkpoints do nothing, even in other tests.
thread_local! {
    static UPGRADE_CUT: std::cell::RefCell<Option<String>> = const { std::cell::RefCell::new(None) };
}

pub fn checkpoint(name: &str) {
    if UPGRADE_CUT.with_borrow(|point| point.as_deref() == Some(name)) {
        std::fs::write("../reached", name).unwrap();
        if name == "full-history" {
            let start = std::time::Instant::now();
            while std::path::Path::new("../reached").exists() {
                assert!(start.elapsed().as_secs() < 45);
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
            assert_eq!(std::fs::read_to_string("../full").unwrap(), name);
            return;
        }
        loop {
            std::thread::park();
        }
    }
}

/// The driver creates one fresh profile per boundary and kills only this
/// child. A second process opens the files through the normal Flutter app.
#[test]
#[ignore = "run with the app's tool/upgrade_v0166/full_disk.py on a temporary image"]
fn recorded_upgrade() {
    let point = std::env::var("UPLINK_UPGRADE_POINT").unwrap();
    assert_eq!(std::fs::read_to_string("../requested").unwrap(), point);
    let record = "standalone.json";
    let bytes = std::fs::read(record).unwrap();
    let mut device = Device::new([]);
    UPGRADE_CUT.set(Some(point.clone()));
    let directory = std::env::current_dir().unwrap();
    let db = directory.join("secret-chats.key");
    let history = directory.join("standalone.json.history");
    // Also try a failed backup without a hard link, as on volumes that don't allow them.
    let link = (point != "full-history").then_some(record);
    let result = device.turn(|core| chats_begin(core, db.to_str(), history.to_str(), 0, Some(&bytes), link, false));
    assert!(matches!(point.as_str(), "full" | "full-history"), "did not reach {point}: {result:?}");
    assert!(result.unwrap().needs.is_some());
    assert!(!device.core.chats.are_open());
    assert_eq!(std::fs::read(record).unwrap(), bytes);
}

/// What the Dart answered that kept these before (`vectors/chats_v1.json`).
#[derive(Deserialize)]
struct Run {
    base: i64,
    notes: bool,
    /// Whether how the conversations stood was noted before the first step.
    found: bool,
    start: Value,
    steps: Vec<Step>,
}
#[derive(Deserialize)]
struct Step {
    now: i64,
    op: Vec<Value>,
    said: Value,
    read: Value,
    changed: Vec<String>,
    marks: Value,
    history: (Option<i64>, Option<i64>, Option<u32>, Value),
    unread: Value,
    list: Value,
    state: Value,
}

fn text(value: &Value) -> &str {
    value.as_str().unwrap()
}

fn begin(core: &mut Core, file: Option<&str>, old_form: Option<&str>) -> Result<bool, Refusal> {
    chats_begin(core, file, old_form, 0, None, None, false).map(|it| it.read)
}

fn take_in(core: &mut Core, text: &[u8]) -> bool {
    let now = core.now;
    core.chats.take_in(text, None, now).unwrap()
}

/// The conversations an old version kept as `record` are all there is.
fn began_from(core: &mut Core, record: &[u8]) -> bool {
    chats_begin(core, None, None, 0, Some(record), None, false).unwrap().read
}

fn past(rows: &Value) -> Vec<PastRow> {
    let row = |row: &Value| PastRow {
        body: text(&row[0]).into(),
        at: row[1].as_i64().unwrap(),
        out: row[2].as_bool().unwrap(),
        mid: row[3].as_str().unwrap_or_default().into(),
        kept: 0,
    };
    rows.as_array().unwrap().iter().map(row).collect()
}

fn state(chats: &mut Chats) -> Value {
    let all: Value = serde_json::from_slice(&chats.export()).unwrap();
    let short = |t: &Value| {
        let rows = t["rows"].as_array().unwrap();
        let shown: Vec<_> =
            rows[rows.len().saturating_sub(40)..].iter().map(|r| json!([r["i"], r["b"], r["t"], r["o"], r["s"], r["n"], r["m"], r["k"]])).collect();
        (text(&t["a"]).to_owned(), json!([t["m"], t["u"], t["ra"], t["ar"], t["p"], t["mu"], t["d"], shown, rows.len()]))
    };
    let threads: serde_json::Map<_, _> = all["threads"].as_array().unwrap().iter().map(short).collect();
    json!({ "next": all["next"], "threads": threads })
}

/// Does one step, and gives what it answered as the recording has it.
fn step(core: &mut Core, op: &[Value]) -> Value {
    let id = |core: &Core, name: &Value| core.chats.with(text(name)).map_or(-1, |t| core.chats.all[t].head.id);
    let state = |at: &Value| at.as_str().map(|it| ChatState::named(it).unwrap());
    match text(&op[0]) {
        "in" => {
            let kept = chat_in(core, text(&op[1]), text(&op[2]), op[3].as_i64().unwrap(), op[4].as_bool().unwrap(), op[5].as_str());
            return json!([kept.at, kept.added]);
        }
        "out" => return json!(chat_out(core, text(&op[1]), text(&op[2]), op[3].as_i64(), op[4].as_str(), state(&op[5]))),
        "state" => chat_state(core, op[1].as_i64().unwrap(), state(&op[2]).unwrap()),
        "take_back" => chat_take_back(core, op[1].as_i64().unwrap()),
        "delete_row" => {
            chat_delete_row(core, op[1].as_i64().unwrap());
        }
        "call" => chat_call(core, text(&op[1]), text(&op[2]), op[3].as_i64().unwrap(), op[4].as_bool().unwrap()),
        "read_up_to" => return json!(chat_read_up_to(core, text(&op[1]), op[2].as_i64().unwrap())),
        "read" => chat_read(core, id(core, &op[1])),
        "open" => chat_open(core, id(core, &op[1])),
        "archive" => chat_mark(core, id(core, &op[1]), ChatMark::Archived, op[2].as_bool().unwrap()),
        "flag" => chat_mark(core, id(core, &op[1]), ChatMark::named(text(&op[2])).unwrap(), op[3].as_bool().unwrap()),
        "draft" => chat_draft(core, id(core, &op[1]), text(&op[2])),
        "delete" => chats_delete(core, vec![id(core, &op[1])]),
        "marks" => {
            let said = op[1].as_object().unwrap().iter().map(|(name, at)| ChatSaid { name: name.clone(), at: at.as_i64().unwrap() });
            chats_take_marks(core, said.collect());
        }
        "friends" => {
            let names = |at: &Value| at.as_array().unwrap().iter().map(|it| text(it).to_owned()).collect::<Vec<_>>();
            let (yes, all) = (names(&op[1]), names(&op[2]));
            return json!(chats_friends(core, yes.iter().map(String::as_str).collect(), all.iter().map(String::as_str).collect()));
        }
        "thread" => {
            chat_with(core, text(&op[1]));
        }
        "keep" => return json!(chat_keep_history(core, text(&op[1]), past(&op[2]), op[3].as_i64())),
        other => panic!("{other}"),
    }
    Value::Null
}

/// Where a device keeps its conversations: a file of its own, or the blocks a browser was handed.
enum Kept {
    File(std::path::PathBuf),
    Blocks,
}

impl Kept {
    fn shelf(&self, device: &Device) -> Desk {
        match self {
            Self::File(path) => open(&mut Core::default(), Some(path.to_str().unwrap()), None, false).unwrap(),
            Self::Blocks => in_memory(&mut device.blocks()).unwrap(),
        }
    }
}

/// Runs a recording and compares everything after every step. The core is put away and opened again all along.
fn replay(run: &Run, n: usize, kept: &Kept) {
    let mut device = Device::new([]);
    let shelf = kept.shelf(&device);
    let mut threads = serde_json::Map::new();
    device.now = run.steps[0].now;
    device.turn(|core| {
        *core.chats = Chats::on(shelf, run.base, Marks::default());
        core.chats.notes = run.notes;
        if !run.start.is_null() {
            assert!(take_in(core, run.start.to_string().as_bytes()));
            if run.found {
                chats_find_marks(core);
            }
        }
        chats_friends(core, vec!["maya", "Sam", "kim@relay.example"], vec!["maya", "Sam", "kim@relay.example", "nobody"]);
        friends_begin(core, false, Routes::default());
    });
    for (i, one) in run.steps.iter().enumerate() {
        // The clock may go back.
        device.now = one.now;
        if i % 3 == n % 3 {
            let mut was = std::mem::take(&mut *device.core.chats);
            was.shelf = Desk::default();
            let shelf = kept.shelf(&device);
            let again = Chats::on(shelf, run.base, Marks::default());
            // The rest is told again when a core is opened, but for what is only of the moment.
            *device.core.chats = Chats { marks: was.marks, friends: was.friends, notes: was.notes, open: was.open, rev: was.rev, ..again };
            for (it, had) in device.core.chats.all.iter_mut().zip(&was.all) {
                it.rev = had.rev;
            }
        }
        device.turn(friends_forget);
        let before: Vec<_> = device.core.chats.all.iter().map(|it| (it.head.address.clone(), it.rev)).collect();
        let rev = device.core.chats.rev;
        let place = format!("run {n}, step {i}: {}", json!(one.op));
        let list = |core: &Core| super::chats(core, true).unwrap().chats;
        let mut lines = list(&device.core);
        let (said, news) = device.turn(|core| (step(core, &one.op), super::chats(core, false)));
        assert_eq!(said, one.said, "{place}");
        // Who took in what changed has the list as it is.
        if let Some(news) = news {
            lines.retain(|it| !news.gone.contains(&it.id));
            for line in news.chats {
                match lines.iter_mut().find(|it| it.id == line.id) {
                    Some(had) => *had = line,
                    None => lines.push(line),
                }
            }
        }
        assert_eq!(lines, list(&device.core), "what changed, {place}");
        assert_eq!(to_tell(&device), one.read, "read, {place}");
        let chats = &device.core.chats;
        let mut changed: Vec<_> = chats
            .all
            .iter()
            .filter(|it| it.rev != before.iter().find(|had| had.0 == it.head.address).map_or(0, |had| had.1))
            .map(|it| it.head.address.clone())
            .collect();
        if chats.rev != rev {
            changed.push(String::new());
        }
        let joined = one.op[0] == "friends" && one.said == true;
        if !joined {
            changed.sort();
            let mut expected = one.changed.clone();
            expected.sort();
            assert_eq!(changed, expected, "changed, {place}");
        }
        assert_eq!(serde_json::from_str::<Value>(&chats.marks.to_keep()).unwrap(), one.marks, "marks, {place}");
        device.turn(|core| {
            let (since, before, most, expected) = &one.history;
            let short = |rows: &[PastRow]| {
                let end = rows.len().saturating_sub(6);
                let shown = rows.iter().enumerate().filter(|(i, _)| *i < 6 || *i >= end);
                shown.map(|(_, r)| json!([r.body, r.at, r.out, Some(&r.mid).filter(|mid| !mid.is_empty()), r.kept])).collect::<Vec<_>>()
            };
            let history: serde_json::Map<_, _> =
                chats_history(core, *most, *since, *before).iter().map(|c| (c.address.clone(), json!(short(&c.rows)))).collect();
            assert_eq!(&Value::Object(history), expected, "history, {place}");
            if run.notes {
                chats_notes(core, true);
            }
            let unread: Vec<_> = core.chats.all.iter().filter(|it| it.head.unread).map(|it| (it.head.id, it.head.address.clone())).collect();
            let unread: serde_json::Map<_, _> = unread
                .into_iter()
                .map(|(id, address)| {
                    let it = chat_unread(core, id, 3);
                    (address, json!([it.total, it.rows.iter().map(|r| r.id).collect::<Vec<_>>()]))
                })
                .collect();
            assert_eq!(Value::Object(unread), one.unread, "unread, {place}");
            // Only the conversations a step changed are in the recording.
            let gone: Vec<String> = serde_json::from_value(one.state["gone"].clone()).unwrap();
            threads.retain(|address, _| !gone.contains(address));
            threads.extend(one.state["threads"].as_object().unwrap().clone());
            let expected = json!({ "next": one.state["next"], "threads": threads });
            assert_eq!(state(&mut core.chats), expected, "state, {place}");
        });
        // The face puts the list in order. It has what it needs for that, and what each line says.
        let list = list(&device.core);
        for (archived, lines) in one.list.as_array().unwrap().iter().enumerate() {
            let shown = list
                .iter()
                .filter(|it| it.archived == (archived == 1) && (it.last.is_some() || it.draft.is_some() || (run.notes && it.address == NOTES)));
            let line = |it: &ChatLine| {
                let last = it.last.as_ref();
                let at = last.map_or(it.made, |row| row.at).min(one.now);
                json!([it.address, at, it.unread, last.is_some_and(|row| row.state == ChatState::Failed), it.draft, last.map(|row| &row.body)])
            };
            let mut shown: Vec<_> = shown.map(|it| line(it).to_string()).collect();
            let mut expected: Vec<_> = lines.as_array().unwrap().iter().map(Value::to_string).collect();
            shown.sort();
            expected.sort();
            assert_eq!(shown, expected, "list, {place}");
        }
    }
}

/// What was read that the account's other devices are to be told: each `[address, up to]`.
fn to_tell(device: &Device) -> Value {
    let kept = device.kept("read_out");
    let kept: serde_json::Map<_, _> = if kept.is_empty() { Default::default() } else { serde_json::from_str(kept).unwrap() };
    kept.into_iter().map(|(address, at)| json!([address, at])).collect()
}

/// A new folder, gone when the test is over.
struct Folder(std::path::PathBuf);

impl Folder {
    fn new(name: &str) -> Self {
        let path = std::env::temp_dir().join(format!("uplink-core-{}-{name}", std::process::id()));
        std::fs::create_dir_all(&path).unwrap();
        Self(path)
    }
    fn file(&self, name: &str) -> String {
        self.0.join(name).to_str().unwrap().into()
    }
}
impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn the_same_comes_of_everything_as_did_in_dart() {
    let file = std::env::var("CHATS").unwrap_or(concat!(env!("CARGO_MANIFEST_DIR"), "/vectors/chats_v1.json").into());
    let runs: Vec<Run> = serde_json::from_slice(&std::fs::read(file).unwrap()).unwrap();
    let folder = Folder::new("replay");
    std::thread::scope(|scope| {
        let (runs, folder) = (&runs, &folder);
        for part in 0..8 {
            scope.spawn(move || {
                for (n, run) in runs.iter().enumerate().filter(|(n, _)| n % 8 == part) {
                    replay(run, n, &Kept::Blocks);
                    replay(run, n, &Kept::File(folder.0.join(n.to_string())));
                }
            });
        }
    });
}

#[test]
fn half_an_emoji_an_old_version_kept_is_read_all_the_same() {
    let old = br#"{"next":9,"threads":[{"id":3,"a":"@maya","m":5,"d":"half \ud83d","rows":[{"i":7,"b":"\ud83d\ude80 cut \ud83d","t":6}]}]}"#;
    let mut device = Device::new([]);
    assert!(device.turn(|core| began_from(core, old)));
    let line = &super::chats(&device.core, true).unwrap().chats[0];
    assert_eq!((line.draft.as_deref(), line.last.as_ref().unwrap().body.as_str()), (Some("half \u{fffd}"), "\u{1f680} cut \u{fffd}"));
    assert_eq!((line.read_at, line.unread), (6, false), "read, from before there were read marks");
    assert!(!device.turn(|core| began_from(core, b"{\"threads\":7}")));
}

#[test]
fn an_odd_row_is_no_reason_to_leave_out_the_rest() {
    let row = |more: &str| {
        format!(r#"{{"next":9,"threads":[{{"id":3,"a":"@maya","rows":[{{"i":1,"b":"good","t":5}},{{"i":2,"b":"odd","t":6{more}}}]}}]}}"#)
    };
    let mut device = Device::new([]);
    let mut words = |text: &str| {
        assert!(device.turn(|core| began_from(core, text.as_bytes())), "{text}");
        device.turn(|core| chat_rows(core, 3, 0)).iter().rev().map(|row| (row.body.clone(), row.at)).collect::<Vec<_>>()
    };
    let good = ("good".to_owned(), 5_i64);
    let late = 8_640_000_000_000_000;
    for more in [r#","m":"\ud800""#, r#","m":7"#, r#","n":"\ud800""#, r#","s":"\ud800""#, r#","k":1e21"#, r#","k":1.5"#, r#","o":1"#] {
        assert_eq!(words(&row(more)), [good.clone(), ("odd".into(), 6)], "{more}");
    }
    assert_eq!(words(&row("").replace("6}", "1e+300}")), [good.clone(), ("odd".into(), late)]);
    assert_eq!(words(&row("").replace("\"i\":2", "\"i\":null")), vec![good.clone()], "one with no number can't be kept");
    assert_eq!(words(&row("").replace("},{", "},[],{")), [good.clone(), ("odd".into(), 6)]);
    assert_eq!(words(&row("").replace("\"rows\"", "\"ra\":9223372036854775807,\"rows\"")).len(), 2);
    assert_eq!(device.core.chats.all[0].head.read_at, late);
}

const NOW: i64 = 50_000_000;
const MINUTE: i64 = 60_000;

/// A device with two friends, and nothing said yet.
fn seat() -> Device {
    let mut device = Device::new([]);
    device.now = NOW;
    device.turn(|core| {
        begin(core, None, None).unwrap();
        chats_friends(core, vec!["maya", "sam"], vec!["maya", "sam"]);
    });
    device
}

/// Each row of a conversation, the oldest first: its words, when it was written, and its name.
fn held(core: &mut Core, address: &str) -> Value {
    let thread = chat_with(core, address);
    core.chats.rows(thread).into_iter().map(|at| json!([at.row.body, at.row.at, at.row.mid])).collect()
}

/// Another device hands over `rows`: the words, when, whether they are the person's own, and the name. How many were new.
fn hand(core: &mut Core, address: &str, rows: &Value) -> u32 {
    chat_keep_history(core, address, past(rows), None)
}

/// Takes in a conversation with `@maya` as an old version kept it, its number 3.
fn import(core: &mut Core, mut thread: Value) {
    (thread["id"], thread["a"]) = (3.into(), "@maya".into());
    assert!(began_from(core, json!({"threads": [thread]}).to_string().as_bytes()));
    chats_friends(core, vec!["maya", "sam"], vec!["maya", "sam"]);
}

fn row(core: &mut Core, id: i64) -> Row {
    core.chats.shelf.row(id).unwrap().row
}

#[test]
fn one_moment_keeps_its_order() {
    assert_eq!(oldest_first(vec![7, i64::MAX, 7, i64::MIN, -1, 7]), [3, 4, 0, 2, 5, 1]);
}

#[test]
fn a_handover_reuses_nearby_rows_without_crossing_directions_or_matching_a_row_twice() {
    seat().turn(|core| {
        let rows = |n| Value::Array((0..300).map(|i| json!([format!("row {n} {i}"), n * 1000 + i, true, null])).collect());
        for n in 0..20 {
            assert_eq!(hand(core, "@maya", &rows(n)), 300);
        }
        for n in (0..20).rev() {
            assert_eq!(hand(core, "@maya", &rows(n)), 0);
        }
        // One may take the old row's name, another is a repeat and the third was written by Maya.
        let some = json!([["row 1 1", 1001, true, "one"], ["row 1 1", 1002, true, "two"], ["row 1 1", 1001, false, "three"]]);
        assert_eq!(hand(core, "@maya", &some), 2);
        assert_eq!(hand(core, "@maya", &some), 0);
        assert_eq!(held(core, "@maya").as_array().unwrap().len(), 6002);
    });
}

#[test]
fn a_row_with_no_name_takes_that_of_the_nearest_copy() {
    seat().turn(|core| {
        hand(core, "@maya", &json!([["lol", 1000, false, null], ["lol", 3000, false, null], ["lol", 4000, true, null]]));
        // Neither the person's own nor a line about a call is it, though they are nearer.
        chat_call(core, "@maya", "lol", 5000, false);
        let kept = chat_in(core, "@maya", "lol", 5000, false, Some("a"));
        assert_eq!((kept.at, kept.added), (3000, false));
        assert_eq!(held(core, "@maya"), json!([["lol", 1000, null], ["lol", 3000, "a"], ["lol", 4000, null], ["lol", 5000, null]]));
        // It is that message alone from then on.
        assert_eq!(hand(core, "@maya", &json!([["lol", 1000, false, "b"], ["lol", 1000, false, "b"]])), 0);
        assert_eq!(hand(core, "@maya", &json!([["lol", 3000, false, "c"]])), 1);
        assert!(chat_in(core, "@maya", "lol", 3000, false, Some("d")).added);
        assert_eq!(held(core, "@maya")[0], json!(["lol", 1000, "b"]));
    });
}

#[test]
fn two_that_say_the_same_are_one_message_where_they_are_near() {
    // News is kept later than it says, a millisecond after another row, on the one device it came to first.
    for (out, apart, after_another, one) in [
        (true, 5000, false, true),
        (true, 5001, false, false),
        (true, 5001, true, false),
        (false, 5000, false, true),
        (false, 5001, false, false),
        (false, 5001, true, true),
        (false, 10 * MINUTE, true, true),
        (false, 10 * MINUTE + 1, true, false),
    ] {
        let another = if after_another { json!(["another", apart - 1, true, "b"]) } else { json!(["", 0, true, null]) };
        for (here, there) in [(0, apart), (apart, 0)] {
            let what = format!("{here} and {there}, ours: {out}, after another: {after_another}");
            let new =
                |rows: &Value, of: usize| assert_eq!(rows.as_array().unwrap().len(), of + usize::from(after_another) + usize::from(!one), "{what}");
            // A copy comes, and then the same is handed over.
            seat().turn(|core| {
                hand(core, "@maya", &json!([["ok", here, out, null], another]));
                if out {
                    chat_out(core, "@maya", "ok", Some(there), Some("a"), None);
                } else {
                    chat_in(core, "@maya", "ok", there, false, Some("a"));
                }
                new(&held(core, "@maya"), 1);
            });
            seat().turn(|core| {
                hand(core, "@maya", &json!([["ok", here, out, null]]));
                hand(core, "@maya", &json!([["ok", there, out, "a"], another]));
                new(&held(core, "@maya"), 1);
            });
        }
    }
}

#[test]
fn one_that_never_went_goes_as_the_message_it_becomes() {
    seat().turn(|core| {
        // Written again at once and taken this time, or sent from another device of the account.
        for (address, copy, then) in [("@maya", None, ChatState::Sending), ("@sam", Some(ChatState::Sent), ChatState::Sent)] {
            let id = chat_out(core, address, "ok", Some(100_000), None, None);
            chat_state(core, id, ChatState::Failed);
            let was = row(core, id).kept;
            assert_eq!(chat_out(core, address, "ok", Some(102_000), Some("a"), copy), id);
            let now = row(core, id);
            assert_eq!((now.state, now.mid.as_deref(), now.kept > was), (then, Some("a"), copy.is_some()));
        }
    });
}

#[test]
fn an_answer_that_is_here_already_reads_what_came_before() {
    seat().turn(|core| {
        hand(core, "@maya", &json!([["coming?", 1000, false, "a"], ["on my way", 2000, true, "b"]]));
        assert_eq!(core.chats.all[0].head.read_at, 0);
        chat_out(core, "@maya", "on my way", Some(2000), Some("b"), None);
        assert_eq!(core.chats.all[0].head.read_at, 2000);
    });
}

#[test]
fn a_message_cut_short_is_kept_until_the_whole_is_here() {
    let cut = |words: &str| format!("{words}{CUT}");
    seat().turn(|core| {
        let one = json!([cut("A long one"), 2000, true, "a"]);
        assert_eq!([json!([one]), json!([one, one])].map(|rows| hand(core, "@maya", &rows)), [1, 0]);
        // Its name is left for the whole of it.
        chat_out(core, "@maya", "A long one, all of it", Some(2000), Some("a"), None);
        assert_eq!(held(core, "@maya"), json!([[cut("A long one"), 2000, null], ["A long one, all of it", 2000, "a"]]));
        assert_eq!(hand(core, "@maya", &json!([one])), 0);
    });
    // Handed back with no name to the device that has the whole.
    seat().turn(|core| {
        chat_out(core, "@maya", "A long one, all of it", Some(2000), Some("a"), None);
        chat_out(core, "@maya", "Another", Some(2000), Some("b"), None);
        for (words, at, out, new) in [
            ("A long", 2000, true, 0),
            ("A long one", 2000, false, 1),
            ("A long one", 9000, true, 1),
            ("Another one", 2000, true, 1),
            // Of what stands here cut itself, a longer cut is the same.
            ("Another one, longer", 2000, true, 0),
        ] {
            assert_eq!(hand(core, "@maya", &json!([[cut(words), at, out, null]])), new, "{words} at {at}");
        }
        let two = json!([[cut("A l"), 2000, true, null], [cut("A lo"), 2000, true, null]]);
        assert_eq!(hand(core, "@maya", &two), 1, "each stands for one alone");
    });
}

#[test]
fn a_handover_is_kept_once_and_no_more_than_its_part() {
    seat().turn(|core| {
        let rows: Value = (0..400).map(|n| json!(["ok", n * 1000, n % 3 == 0, n.to_string()])).collect();
        assert_eq!([hand(core, "@maya", &rows), hand(core, "@maya", &rows)], [300, 0]);
        assert_eq!(hand(core, "@sam", &json!([["ok", 1000, false, "a"], ["ok", 1000, false, "a"], ["ok", 1000, false, "b"]])), 2);
    });
}

#[test]
fn what_is_handed_over_goes_by_when_it_was_kept() {
    // One came here last of all, long after it was written, and one is from before the time was noted.
    let kept = [("late", 10, Some(400)), ("old", 250, None), ("first", 1000, Some(100)), ("second", 2000, Some(200)), ("third", 3000, Some(300))];
    let rows: Vec<_> =
        kept.iter().zip(1..).map(|((words, at, kept), id)| json!({"i": id, "b": words, "t": at, "s": "received", "k": kept})).collect();
    seat().turn(|core| {
        import(core, json!({"rows": rows}));
        for (since, before, most, words) in [
            (None, None, None, "late old first second third"),
            (Some(250), None, None, "late old third"),
            (Some(251), None, None, "late third"),
            (Some(401), None, None, ""),
            (None, Some(250), None, "first second"),
            (Some(200), Some(300), None, "old second"),
            (None, None, Some(2), "second third"),
            (Some(250), None, Some(2), "old third"),
            (Some(250), Some(400), Some(1), "third"),
            (None, None, Some(0), ""),
        ] {
            let past = chats_history(core, most, since, before);
            let found: Vec<_> = past.iter().flat_map(|chat| &chat.rows).map(|row| row.body.as_str()).collect();
            assert_eq!(found.join(" "), words, "{since:?} {before:?} {most:?}");
        }
        // In a long conversation, the oldest came last.
        for n in 0..600 {
            chat_in(core, "@sam", "one of many", 1_000_000 - n * 1000, false, Some(&n.to_string()));
        }
        assert_eq!([None, Some(300)].map(|most| chats_history(core, most, None, None)[1].rows.len()), [600, 300]);
    });
}

#[test]
fn the_person_is_told_once_of_what_they_have_not_seen() {
    let mut device = seat();
    device.turn(|core| {
        friends_begin(core, false, Routes::default());
        let thread = chat_with(core, "@maya");
        let tell = |core: &mut Core, at: i64, mid: &str| chat_in(core, "@maya", "hello", at, false, Some(mid)).tell;
        assert_eq!([tell(core, 5000, "a"), tell(core, 5000, "a")], [true, false]);
        // In front of them it is read as it comes, and the account's other devices are told.
        chat_open(core, thread);
        assert!(!tell(core, 6000, "b"));
        chat_open(core, -1);
        assert!(!tell(core, 5500, "c"), "read elsewhere before it came here");
        chat_mark(core, thread, ChatMark::Muted, true);
        assert!(!tell(core, 7000, "d"));
        assert!(core.chats.all[0].head.unread);
    });
    assert_eq!(to_tell(&device), json!([["@maya", 6000]]));
}

#[test]
fn the_newest_are_given_and_what_is_unread_is_counted() {
    // Kept by an old version, and not in the order they were written in.
    let rows = [(1, 40, false, None), (2, 90, false, None), (3, 80, false, None), (4, 95, false, Some("call")), (5, 99, true, None)]
        .map(|(id, at, out, about)| json!({"i": id, "b": "hello", "t": at, "o": out, "n": about}));
    seat().turn(|core| {
        import(core, json!({"u": true, "ra": 40, "rows": rows}));
        let ids = |rows: Vec<ChatRow>| rows.iter().map(|row| row.id).collect::<Vec<_>>();
        assert_eq!([0, 2, 9].map(|most| ids(chat_rows(core, 3, most))), [vec![5, 4, 3, 2, 1], vec![5, 4], vec![5, 4, 3, 2, 1]]);
        assert_eq!([0, 1, 9].map(|most| chat_unread(core, 3, most)).map(|it| (it.total, ids(it.rows))), [(2, vec![]), (2, vec![3]), (2, vec![2, 3])]);
    });
}

#[test]
fn an_old_conversation_comes_back_as_it_was_and_goes_on() {
    let rows = json!([
        {"i": 1, "b": "\u{feff}tomorrow", "t": 2 * NOW, "o": false, "s": "received"},
        {"i": 2, "b": "mine \"\\\n", "t": 5000, "o": true, "s": "failed", "m": "a", "k": NOW + 700},
        {"i": 8, "b": "Missed call", "t": 6000, "o": false, "s": "received", "n": "call"},
    ]);
    let thread = json!({"id": 3, "a": "@maya", "m": 5, "u": false, "ra": 7, "ar": true, "p": true, "mu": true, "d": "half", "rows": rows});
    let old = json!({"next": 20, "threads": [thread]});
    let mut more = old.clone();
    // What a later version adds is passed over.
    for at in ["", "/threads/0", "/threads/0/rows/0"] {
        more.pointer_mut(at).unwrap()["later"] = json!([1, {"a": null}]);
    }
    seat().turn(|core| {
        assert!(take_in(core, more.to_string().as_bytes()));
        let mut again: Value = serde_json::from_slice(&chats_export(core)).unwrap();
        assert_eq!(again.as_object_mut().unwrap().remove("core"), Some(json!(1)));
        assert_eq!(again, old);
        // Numbers and kept times go on from the last, though the clock is behind them.
        let id = chat_out(core, "@sam", "hi", Some(10), None, None);
        assert_eq!((id, row(core, id).kept), (20, Some(NOW + 701)));
        // One goes before the first that was written after it, and a handover puts all in order.
        chat_in(core, "@maya", "new", 4000, false, None);
        assert_eq!(held(core, "@maya")[0][0], "new");
        hand(core, "@maya", &json!([["handed", 5500, true, null]]));
        let times: Vec<_> = held(core, "@maya").as_array().unwrap().iter().map(|row| row[1].as_i64().unwrap()).collect();
        assert_eq!(times, [4000, 5000, 5500, 6000, 2 * NOW]);
    });
    // From before there were read marks, and with no next number: read up to the newest, wherever it stands.
    seat().turn(|core| {
        import(core, json!({"rows": rows}));
        assert_eq!((core.chats.all[0].head.read_at, chat_out(core, "@sam", "hi", None, None, None)), (2 * NOW, 9));
    });
}

#[test]
fn one_said_now_goes_last_though_a_friend_wrote_tomorrow() {
    seat().turn(|core| {
        chat_in(core, "@maya", "tomorrow", 2 * NOW, true, None);
        chat_out(core, "@maya", "now", None, None, None);
        // One from before goes over both, and what is handed over puts all in the order they were written in.
        chat_in(core, "@maya", "before", 4000, false, None);
        assert_eq!(held(core, "@maya"), json!([["before", 4000, null], ["tomorrow", 2 * NOW, null], ["now", NOW, null]]));
        hand(core, "@maya", &json!([["then", 5000, false, null]]));
        assert_eq!(held(core, "@maya"), json!([["before", 4000, null], ["then", 5000, null], ["now", NOW, null], ["tomorrow", 2 * NOW, null]]));
    });
}

#[test]
fn a_mark_is_no_reason_to_begin_a_conversation() {
    seat().turn(|core| {
        assert_eq!([("@stranger", 5000), ("+15551230000", 5000), ("@maya", 0)].map(|(who, at)| chat_read_up_to(core, who, at)), [false; 3]);
        assert!(core.chats.all.is_empty());
        // With a friend it is kept for what comes.
        assert!(chat_read_up_to(core, "@maya", 5000));
        chat_in(core, "@maya", "read on the phone", 4000, false, None);
        assert!(!core.chats.all[0].head.unread);
    });
}

#[test]
fn news_brings_an_archived_conversation_back() {
    let archived = |core: &Core| (core.chats.all[0].head.archived, core.chats.all[0].head.unread);
    let put_away = |core: &mut Core| {
        chat_in(core, "@maya", "see you there", 1000, true, None);
        chat_out(core, "@maya", "see you", Some(2000), None, None);
        let thread = chat_with(core, "@maya");
        chat_mark(core, thread, ChatMark::Archived, true);
    };
    let hand_over = |core: &mut Core, at: i64| chat_keep_history(core, "@maya", past(&json!([["handed", at, false, null]])), Some(2000));
    seat().turn(|core| {
        put_away(core);
        chat_in(core, "@maya", "from last week", 500, false, None);
        assert_eq!(archived(core), (true, false), "a copy of what was read long ago");
        // Read on another device, which had it after this one was archived: it came back there.
        chat_read_up_to(core, "@maya", 2 * NOW);
        chat_in(core, "@maya", "running late", NOW + 3000, false, None);
        assert_eq!(archived(core), (false, false));
    });
    // Handed over late, and written before the archive: news where it was archived without it, which the others are told.
    seat().turn(|core| {
        put_away(core);
        hand_over(core, 3000);
        assert_eq!(archived(core), (false, true));
        assert!(core.chats.marks.of(ChatMark::Archived, "@maya").unwrap() < 0);
    });
    // Archived on another device, it was there to be seen.
    seat().turn(|core| {
        chats_take_marks(core, vec![ChatSaid { name: "archived:@maya".into(), at: 9000 }]);
        hand_over(core, 3000);
        assert_eq!(archived(core), (true, true));
        hand_over(core, 9500);
        assert_eq!(archived(core), (false, true));
    });
    // Said no earlier than the friend wrote, whose clock may be ahead.
    seat().turn(|core| {
        chat_in(core, "@maya", "tomorrow", 2 * NOW, true, None);
        put_away(core);
        assert_eq!(core.chats.marks.of(ChatMark::Archived, "@maya"), Some(2 * NOW));
    });
}

#[test]
fn the_newer_word_on_a_conversation_is_what_stands() {
    let (mut marks, pinned) = (Marks::default(), "pinned:@maya");
    assert_eq!([500, 500, -500, 400, 0, -600].map(|at| marks.take(pinned, at)), [true, false, false, false, false, true]);
    // Said here after all that, though this clock is behind.
    marks.say(ChatMark::Pinned, "@Maya", true, 100, 0);
    assert_eq!((marks.of(ChatMark::Pinned, "@maya"), marks.said_here(ChatMark::Pinned, "@maya")), (Some(601), true));
    assert!(marks.take(pinned, 700) && !marks.said_here(ChatMark::Pinned, "@maya"));
    assert!(!marks.found(ChatMark::Pinned, "@maya", false, 900));
    // Of more than are kept, one that was taken off goes first, and then the oldest.
    marks.take("muted:@maya", -5000);
    (0..1499).for_each(|n| assert!(marks.take(&format!("muted:@{n}"), 9000)));
    let both = |marks: &Marks| [ChatMark::Muted, ChatMark::Pinned].map(|mark| marks.of(mark, "@maya"));
    assert_eq!(both(&Marks::kept(&marks.to_keep())), [None, Some(700)]);
    marks.take("muted:@another", 9000);
    assert_eq!(both(&marks), [None, None]);
}

#[test]
fn nothing_of_what_was_deleted_stays_in_a_browser() {
    let mut device = seat();
    let two = device.turn(|core| {
        chat_in(core, "@maya", "one", 1000, true, None);
        chat_out(core, "@maya", "two", None, None, None)
    });
    let has = |device: &Device| {
        let kept: Vec<_> = device.blocks().into_iter().flat_map(|it| it.bytes.unwrap()).collect();
        ["maya", "one", "two"].map(|word| str::from_utf8(&kept).unwrap().contains(word))
    };
    device.turn(|core| chat_delete_row(core, two));
    assert_eq!(has(&device), [true, true, false]);
    device.turn(|core| {
        let thread = chat_with(core, "@maya");
        chats_delete(core, vec![thread]);
    });
    assert_eq!(has(&device), [false; 3]);
}

/// Numbers by chance, the same ones each time.
struct Dice(u64);

impl Dice {
    fn roll(&mut self, sides: u64) -> usize {
        for (left, by) in [(true, 13), (false, 7), (true, 17)] {
            self.0 ^= if left { self.0 << by } else { self.0 >> by };
        }
        (self.0 % sides) as usize
    }
}

#[test]
fn two_devices_of_an_account_end_with_every_message_once() {
    /// Hands one device what the other kept from a time on. Where it is to ask from next.
    fn catch_up(devices: &mut [Device; 2], to: usize, from: i64) -> i64 {
        let read: Vec<_> = devices[1 - to].core.chats.all.iter().map(|it| (it.head.address.clone(), it.head.read_at)).collect();
        let past = devices[1 - to].turn(|core| chats_history(core, None, Some(from), None));
        let newest = past.iter().flat_map(|chat| &chat.rows).map(|row| row.kept + 1).max();
        for chat in past {
            let read_at = read.iter().find(|it| it.0 == chat.address).map(|it| it.1);
            devices[to].turn(|core| chat_keep_history(core, &chat.address, chat.rows, read_at));
        }
        newest.unwrap_or(from)
    }
    let mut dice = Dice(20_261_207);
    for round in 0..25 {
        let (mut devices, mut from) = ([seat(), seat()], [0, 0]);
        let (mut said, mut on_the_way) = (Vec::new(), Vec::new());
        for step in 0..80 {
            let (at, to, address) = (NOW + step * 1000, dice.roll(2), ["@maya", "@sam"][dice.roll(2)]);
            let words = if dice.roll(3) == 0 { "ok".into() } else { format!("message {step}") };
            let mid = format!("{step:02}");
            match dice.roll(5) {
                0 => {
                    // By a clock that may be behind. It may come to both, and its copy may be lost.
                    let stamped = at - dice.roll(3) as i64 * 5 * MINUTE;
                    let kept = devices[to].turn(|core| chat_in(core, address, &words, stamped, true, Some(&mid))).at;
                    for (at, fresh) in [(stamped, true), (kept, false)] {
                        if dice.roll(2) == 0 {
                            devices[1 - to].turn(|core| chat_in(core, address, &words, at, fresh, Some(&mid)));
                        }
                    }
                    said.push(mid);
                }
                1 => {
                    on_the_way.push((to, devices[to].turn(|core| chat_out(core, address, &words, Some(at), Some(&mid), None))));
                    if dice.roll(2) == 0 {
                        devices[1 - to].turn(|core| chat_out(core, address, &words, Some(at), Some(&mid), Some(ChatState::Sent)));
                    }
                    said.push(mid);
                }
                2 => {
                    for (who, id) in on_the_way.drain(..) {
                        devices[who].turn(|core| chat_state(core, id, [ChatState::Sent, ChatState::Delivered][dice.roll(2)]));
                    }
                }
                3 => from[to] = catch_up(&mut devices, to, from[to]),
                _ => devices[to].turn(|core| {
                    let thread = chat_with(core, address);
                    chat_read(core, thread);
                }),
            }
        }
        for (who, id) in on_the_way {
            devices[who].turn(|core| chat_state(core, id, ChatState::Sent));
        }
        // Each asks once more, from where it had got to.
        for to in [0, 1] {
            catch_up(&mut devices, to, from[to]);
        }
        for device in &mut devices {
            let threads: Vec<_> = device.core.chats.all.iter().map(|it| it.head.id).collect();
            let rows = device.turn(|core| threads.into_iter().flat_map(|thread| core.chats.rows(thread)).collect::<Vec<_>>());
            let mut names: Vec<_> = rows.into_iter().filter_map(|at| at.row.mid).collect();
            names.sort();
            assert_eq!(names, said, "round {round}");
        }
    }
}

/// Conversations in a file, and what an older version finds beside it.
struct Seat {
    folder: Folder,
    device: Device,
}

impl Seat {
    fn new(name: &str) -> Self {
        let mut it = Self { folder: Folder::new(name), device: Device::new([]) };
        it.device.now = 1000;
        assert!(it.open());
        it
    }
    fn open(&mut self) -> bool {
        self.open_with(None, false)
    }
    fn open_with(&mut self, record: Option<&[u8]>, again: bool) -> bool {
        let (file, old) = (self.folder.file("chats"), self.folder.file("old"));
        self.device.turn(|core| {
            let read = chats_begin(core, Some(&file), Some(&old), 0, record, None, again).unwrap().read;
            chats_friends(core, vec!["maya", "sam"], vec!["maya", "sam"]);
            read
        })
    }
    fn old(&self) -> Value {
        serde_json::from_slice(&std::fs::read(self.folder.file("old")).unwrap()).unwrap()
    }
    /// An older version changes what is in that file and writes it, as it writes them all: with no sign of the core's.
    fn older(&self, change: impl FnOnce(&mut Vec<Value>)) {
        let mut old = self.old();
        assert_eq!(old.as_object_mut().unwrap().remove("core"), Some(json!(1)));
        change(old["threads"].as_array_mut().unwrap());
        std::fs::write(self.folder.file("old"), old.to_string()).unwrap();
    }
    fn hears(&mut self, address: &str, body: &str, at: i64) {
        self.device.now = at;
        self.device.turn(|core| chat_in(core, address, body, at, true, Some(body)));
    }
    /// Every conversation's rows, the oldest first.
    fn words(&mut self) -> Vec<(String, Vec<String>)> {
        self.device.turn(|core| {
            let heads: Vec<_> = core.chats.all.iter().map(|it| (it.head.address.clone(), it.head.id)).collect();
            heads.into_iter().map(|(address, id)| (address, core.chats.rows(id).into_iter().map(|at| at.row.body).collect())).collect()
        })
    }
}

fn said(all: &[(&str, &[&str])]) -> Vec<(String, Vec<String>)> {
    all.iter().map(|(address, words)| ((*address).into(), words.iter().map(|it| (*it).into()).collect())).collect()
}

#[test]
fn what_an_older_version_went_on_with_is_taken_in_again() {
    let mut seat = Seat::new("older");
    seat.hears("@maya", "hello", 900);
    let went = seat.device.turn(|core| chat_out(core, "@maya", "hi", None, Some("b"), None));
    seat.device.turn(|core| chats_keep_old_form(core, 0));
    // That version never had this.
    seat.hears("@maya", "more", 1100);
    seat.older(|threads| {
        let rows = threads[0]["rows"].as_array_mut().unwrap();
        rows[1]["s"] = json!("delivered");
        rows.push(json!({"i": went + 1, "b": "then", "t": 1050, "o": true, "s": "sent", "m": "d", "k": 1050}));
        threads[0]["mu"] = json!(true);
    });
    for _ in 0..2 {
        assert!(seat.open());
        assert_eq!(seat.words(), said(&[("@maya", &["hello", "hi", "then", "more"])]));
        let head = &seat.device.core.chats.all[0].head;
        assert!(head.muted && head.unread, "what it never had is as unread as it was");
        assert_eq!(seat.device.turn(|core| row(core, went)).state, ChatState::Delivered);
        assert_eq!(seat.old()["core"], json!(1), "written again as the core has them");
    }
}

/// What an older version keeps, with `n` messages of Maya's.
fn left(n: i64) -> Vec<u8> {
    let rows: Vec<_> = (1..=n).map(|i| json!({"i": i, "b": format!("message {i} of many"), "t": i, "m": i.to_string()})).collect();
    json!({"prefs": {}, "next": n + 1, "threads": [{"id": 3, "a": "@maya", "rows": rows}]}).to_string().into()
}

#[test]
fn a_full_disk_is_said_and_all_is_as_it_was_until_there_is_room() {
    let text = left(900);
    for is_record in [false, true] {
        let folder = Folder::new(&format!("full {is_record}"));
        let (file, old, record) = (folder.file("chats"), folder.file("old"), folder.file("record"));
        let it = if is_record { &record } else { &old };
        std::fs::write(it, &text).unwrap();
        let mut device = Device::new([]);
        let given = is_record.then_some(text.as_slice());
        let mut open = |pages: Option<u32>, room: Option<u64>| {
            PAGES.set(pages);
            ROOM.set(room);
            let begun = device
                .turn(|core| chats_begin(core, Some(&file), Some(&old), 0, given, Some(&record).filter(|_| is_record).map(|it| it.as_str()), false));
            PAGES.set(None);
            ROOM.set(None);
            let is_open = device.core.chats.are_open();
            assert_eq!(is_open, device.core.database.is_some());
            (begun.unwrap(), is_open)
        };
        let (needs, least) = (room_for(text.len() as u64) as i64, 2 * text.len() as u64);
        let no = (ChatsBegun { read: true, needs: Some(needs) }, false);
        assert_eq!(open(None, Some(least - 1)), no, "it says so before it begins");
        let mut full = 1;
        // Wherever it is that no more goes in.
        while open(Some(full), None) == no {
            assert_eq!(std::fs::read(it).unwrap(), text);
            // An older version finds the same where it may look first.
            assert!(!is_record || std::fs::read(&old).is_ok_and(|it| it == text));
            full += 1;
        }
        assert!(full > 20, "{full}");
        assert_eq!(open(None, Some(0)), (ChatsBegun { read: true, needs: None }, true), "nothing is to be taken in");
        device.turn(|core| assert_eq!(chat_rows(core, 3, 0).len(), 900));
    }
}

#[test]
fn a_turn_that_finds_the_disk_full_fails_and_nothing_of_it_is_kept() {
    let mut seat = Seat::new("filled");
    PAGES.set(Some(1));
    // No fewer than there are.
    seat.open();
    let said = (0..).find_map(|n| {
        let turn = || seat.device.turn(|core| (0..5).for_each(|i| _ = chat_in(core, "@maya", &format!("{n} {i}"), 1000, true, None)));
        let went = std::panic::catch_unwind(std::panic::AssertUnwindSafe(turn));
        went.err().map(|why| (n, why.downcast::<Refusal>().unwrap()))
    });
    PAGES.set(None);
    let (turns, why) = said.unwrap();
    assert!(why.is_full() && turns > 1);
    seat.device = Device::new([]);
    seat.open();
    assert_eq!(seat.words()[0].1.len(), turns * 5);
}

#[test]
fn a_start_without_a_database_or_one_that_fails_cannot_mark_an_import() {
    let folder = Folder::new("import stamp");
    let (file, old) = (folder.file("chats"), folder.file("old"));
    let mut device = Device::new([]);
    device.turn(|core| {
        assert!(chats_begin(core, None, None, 0, None, None, false).unwrap().needs.is_none());
        assert_eq!(core.chats.shelf.note(IMPORTED), None);
        let directory = folder.0.to_str().unwrap();
        assert!(chats_begin(core, Some(directory), Some(&old), 0, None, None, false).is_err());
        assert!(!core.chats.are_open() && core.database.is_none());
    });

    let text = left(9);
    let start = |device: &mut Device| device.turn(|core| chats_begin(core, Some(&file), Some(&old), 0, Some(&text), None, false)).unwrap();
    OLD_FORM.set(OldForm::Not);
    let failed = start(&mut device);
    OLD_FORM.set(OldForm::Fits);
    assert!(failed.needs.is_some());
    let db = Database::open(Some(file.as_ref()), 0, false).unwrap();
    let note = |name: &str| db.one("SELECT value FROM notes WHERE name = ?1", [name], |row| row.get::<_, i64>(0));
    assert!(note(TAKEN).is_some());
    assert_eq!(note(IMPORTED), None);
    drop(db);

    assert_eq!(start(&mut device), ChatsBegun { read: true, needs: None });
    device.turn(|core| {
        assert!(core.chats.shelf.note(IMPORTED).is_some());
        assert_eq!(chat_rows(core, 3, 0).len(), 9);
    });
}

#[test]
fn what_is_in_a_record_is_in_the_old_form_before_it_goes() {
    let (text, mut seat) = (left(9), Seat::new("behind"));
    let (old, record) = (seat.folder.file("old"), seat.folder.file("record"));
    std::fs::write(&record, &text).unwrap();
    let open = |seat: &mut Seat, record: Option<&str>, given: bool| {
        let (file, given) = (seat.folder.file("chats"), given.then_some(text.as_slice()));
        seat.device.turn(|core| chats_begin(core, Some(&file), Some(&old), 0, given, record, false)).unwrap()
    };
    OLD_FORM.set(OldForm::Not);
    // Nowhere else to have it from: the record can't go, and so they are not opened.
    assert!(open(&mut seat, None, true).needs.is_some());
    assert_eq!(open(&mut seat, Some(&record), true), ChatsBegun { read: true, needs: None });
    assert_eq!(std::fs::read(&old).unwrap(), text, "an older version goes on from what it left");
    assert!(!std::path::Path::new(&format!("{old}.new")).exists());
    let all = seat.words();
    assert_eq!(all[0].1.len(), 9);
    // The app ends before the record was written without them; and then it was, over the one that was there.
    for given in [true, false] {
        assert_eq!(open(&mut seat, given.then_some(record.as_str()), given).needs, None);
        assert_eq!((std::fs::read(&old).unwrap(), seat.words()), (text.clone(), all.clone()));
        std::fs::write(format!("{record}.new"), "{}").unwrap();
        std::fs::rename(format!("{record}.new"), &record).unwrap();
    }
    // It is tried again whenever the app is put away.
    seat.device.turn(|core| chats_keep_old_form(core, 1_000_000));
    assert_eq!(std::fs::read(&old).unwrap(), text);
    OLD_FORM.set(OldForm::Fits);
    seat.device.turn(|core| chats_keep_old_form(core, 1_000_000));
    assert_eq!((seat.old()["core"].clone(), std::fs::read(&record).unwrap()), (json!(1), b"{}".to_vec()));
}

#[test]
fn what_an_older_version_wrote_is_kept_before_the_old_form_is_written_over() {
    let mut seat = Seat::new("order");
    seat.hears("@maya", "hello", 1001);
    seat.device.turn(|core| chats_keep_old_form(core, 0));
    seat.older(|threads| threads[0]["rows"].as_array_mut().unwrap().push(json!({"i": 90_000, "b": "then", "t": 1050, "m": "then"})));
    OLD_FORM.set(OldForm::EndsAll);
    assert!(std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| seat.open())).is_err());
    OLD_FORM.set(OldForm::Fits);
    assert_eq!(seat.old()["core"], json!(1));
    seat.device = Device::new([]);
    seat.open();
    assert_eq!(seat.words(), said(&[("@maya", &["hello", "then"])]));
}

#[test]
fn what_an_older_version_began_keeps_the_numbers_it_had_there() {
    let mut seat = Seat::new("numbers");
    seat.hears("@maya", "hello", 1001);
    seat.device.turn(|core| chats_keep_old_form(core, 0));
    let next = seat.old()["next"].as_i64().unwrap();
    seat.hears("@maya", "more", 1100);
    seat.older(|threads| {
        threads[0]["rows"].as_array_mut().unwrap().push(json!({"i": next, "b": "then", "t": 1050, "m": "then"}));
        threads.push(json!({"id": 77, "a": "@sam", "rows": [{"i": next + 1, "b": "hi", "t": 1060, "m": "hi"}]}));
    });
    assert!(seat.open());
    assert_eq!(seat.words(), said(&[("@maya", &["hello", "then", "more"]), ("@sam", &["hi"])]));
    seat.device.turn(|core| {
        assert_eq!((row(core, next).body, row(core, next + 1).body), ("then".into(), "hi".into()));
        assert_eq!(chat_with(core, "@sam"), 77);
        let new = chat_in(core, "@sam", "new", 2000, true, Some("new")).thread;
        assert_eq!((new, chat_rows(core, 77, 1)[0].id), (77, next + 2));
    });
}

#[test]
fn it_is_known_beforehand_whether_an_older_version_left_any() {
    let seat = Seat::new("left over");
    let (file, old) = (seat.folder.file("chats"), seat.folder.file("old"));
    assert!(!chats_left_over(&file, &old), "they are the core's");
    seat.older(|_| {});
    assert!(chats_left_over(&file, &old));
    assert!(!chats_left_over(&file, &seat.folder.file("none")));
    let ours = seat.folder.file("ours");
    std::fs::write(&ours, br#"{"core":1,"next":1,"threads":[]}"#).unwrap();
    assert!(!chats_left_over(&file, &ours) && chats_left_over(&seat.folder.file("gone"), &ours));
}

#[test]
fn only_a_large_pending_history_needs_a_screen_on_android() {
    let folder = Folder::new("screenless");
    let (db, old) = (folder.file("username_chats.db"), folder.file("username_chats.json"));
    assert!(!chats_need_screen(&db, &old));
    let pad = |text: &str, size: u64| {
        let mut bytes = text.as_bytes().to_vec();
        bytes.resize(size as usize, b' ');
        std::fs::write(&old, bytes).unwrap();
    };
    let before = r#"{"next":1,"threads":[]}"#;
    let backup = r#"{"core":1,"next":1,"threads":[]}"#;
    for text in [before, backup] {
        pad(text, SCREENLESS_LIMIT - 1);
        assert!(chats_left_over(&db, &old));
        assert!(!chats_need_screen(&db, &old));
        pad(text, SCREENLESS_LIMIT);
        assert!(chats_need_screen(&db, &old));
    }
    std::fs::write(&db, b"present").unwrap();
    assert!(!chats_need_screen(&db, &old), "a large export already in the database");
    pad(before, SCREENLESS_LIMIT + 1);
    assert!(chats_need_screen(&db, &old), "the earlier app changed a large history");
    assert_eq!(std::fs::metadata(&old).unwrap().len(), SCREENLESS_LIMIT + 1);
}

#[test]
fn no_log_file_is_left_behind() {
    let mut seat = Seat::new("log");
    let log = seat.folder.file("chats-wal");
    let size = || std::fs::metadata(&log).map_or(0, |it| it.len());
    assert_eq!(size(), 0);
    for after in [0, 1_000_000] {
        seat.hears("@maya", &format!("{after}"), 1001);
        assert!(size() > 0);
        seat.device.turn(|core| chats_keep_old_form(core, after));
        assert_eq!(size(), 0, "{after}");
    }
    // Nor once what was deleted is out of the old form.
    seat.device.turn(|core| {
        let thread = chat_with(core, "@maya");
        let last = chat_rows(core, thread, 1)[0].id;
        chat_delete_row(core, last)
    });
    assert!(size() > 0);
    seat.device.wait(1000, |_| {});
    assert_eq!(size(), 0);
}

#[test]
fn an_older_version_can_only_delete_rows_it_saw_even_within_one_millisecond() {
    let mut seat = Seat::new("one-instant");
    seat.hears("@maya", "before", 1001);
    seat.device.now = 5000;
    seat.device.turn(|core| chats_keep_old_form(core, 0));
    seat.hears("@maya", "after", 5000);
    seat.older(|threads| threads[0]["rows"].as_array_mut().unwrap().push(json!({"i": 90000, "b": "there", "t": 6000, "m": "there"})));
    assert!(seat.open());
    assert_eq!(seat.words(), said(&[("@maya", &["before", "after", "there"])]));
    // And when a burst advances the logical clock beyond the wall clock,
    // the older version can still delete a message it actually saw.
    seat.hears("@maya", "burst", 6000);
    seat.hears("@maya", "removed", 6000);
    seat.device.turn(|core| chats_keep_old_form(core, 0));
    seat.hears("@maya", "later", 6000);
    seat.older(|threads| {
        threads[0]["rows"].as_array_mut().unwrap().retain(|row| row["b"] != "removed");
    });
    assert!(seat.open());
    assert_eq!(seat.words(), said(&[("@maya", &["before", "after", "there", "burst", "later"])]));
}

#[test]
fn what_an_older_version_deleted_stays_deleted() {
    let mut seat = Seat::new("deleted");
    for (address, body, at) in [("@maya", "one", 1001), ("@maya", "two", 1002), ("@sam", "three", 1003), ("@kim", "four", 1004)] {
        seat.hears(address, body, at);
    }
    seat.device.turn(|core| chat_call(core, "@maya", "a call", 1005, true));
    seat.device.turn(|core| chats_keep_old_form(core, 0));
    seat.hears("@kim", "five", 1106);
    seat.device.turn(|core| chat_call(core, "@maya", "a later call", 1107, true));
    seat.older(|threads| {
        threads.truncate(1);
        threads[0]["rows"].as_array_mut().unwrap().remove(1);
    });
    seat.open();
    let left = said(&[("@maya", &["one", "a call", "a later call"]), ("@kim", &["five"])]);
    assert_eq!(seat.words(), left, "and what it never knew of stays");

    // A version from before that file starts with nothing, and says nothing of what was here.
    seat.older(|threads| *threads = vec![json!({"id": 5, "a": "@maya", "rows": [{"i": 1, "b": "new there", "t": 1200, "s": "received"}]})]);
    seat.open();
    assert_eq!(seat.words()[0].1, ["one", "a call", "a later call", "new there"]);
    assert_eq!(seat.words()[1].1, ["five"]);
}

#[test]
fn a_record_is_taken_in_once() {
    let mut seat = Seat::new("record");
    let record =
        json!({"prefs": {}, "threads": [{"id": 3, "a": "@maya", "d": "half", "rows": [{"i": 1, "b": "one", "t": 1}, {"i": 2, "b": "two", "t": 2}]}]})
            .to_string();
    assert!(seat.open_with(Some(record.as_bytes()), false));
    assert_eq!(seat.words(), said(&[("@maya", &["one", "two"])]));
    let id = seat.device.core.chats.all[0].head.id;
    seat.device.turn(|core| {
        chat_draft(core, id, "a whole one");
        let last = chat_rows(core, id, 1)[0].id;
        chat_delete_row(core, last)
    });
    // It could not be written without them, and is there at the next start as it was.
    assert!(seat.open_with(Some(record.as_bytes()), false));
    assert_eq!(seat.words(), said(&[("@maya", &["one"])]));
    assert_eq!(seat.device.core.chats.all[0].head.draft.as_deref(), Some("a whole one"));
    assert!(!seat.open_with(Some(b"{"), false));
    assert_eq!(seat.words().len(), 1);
}

#[test]
fn damage_in_a_table_read_at_start_is_recovered_on_the_first_open() {
    for name in ["search_chats", "on_the_way"] {
        let mut seat = Seat::new(name);
        seat.hears("@maya", "still here", 1001);
        seat.device.turn(|core| chats_keep_old_form(core, 0));
        seat.device.turn(chats_end);
        let file = seat.folder.file("chats");
        let page: usize = {
            let db = rusqlite::Connection::open(&file).unwrap();
            db.query_row("SELECT rootpage FROM sqlite_schema WHERE name = ?1", [name], |row| row.get::<_, u32>(0)).unwrap() as usize
        };
        let mut bytes = std::fs::read(&file).unwrap();
        let size = u16::from_be_bytes([bytes[16], bytes[17]]) as usize;
        bytes[(page - 1) * size..page * size].fill(0xa5);
        std::fs::write(&file, bytes).unwrap();
        assert!(seat.open());
        assert_eq!(seat.words(), said(&[("@maya", &["still here"])]));
        assert!(std::fs::read_dir(&seat.folder.0).unwrap().any(|it| it.unwrap().path().to_string_lossy().contains("unreadable")));
    }
}

#[test]
fn a_database_with_damage_is_begun_anew_from_the_form_before() {
    let mut seat = Seat::new("damage");
    for n in 0..300 {
        seat.hears("@maya", &format!("message {n} of many"), 1000 + n);
    }
    seat.hears("@sam", "hello", 2000);
    seat.device.turn(|core| chats_keep_old_form(core, 0));
    let all = seat.words();
    let file = seat.folder.file("chats");
    let damage = |seat: &mut Seat, page: usize| {
        seat.device.turn(chats_end);
        let mut bytes = std::fs::read(&file).unwrap();
        assert!(bytes.len() > (page + 1) * 4096);
        bytes[page * 4096..][..4096].fill(0xa5);
        std::fs::write(&file, bytes).unwrap();
    };
    let pages = std::fs::metadata(&file).unwrap().len() as usize / 4096;
    let mut looked = 0;
    for page in 0..pages - 1 {
        damage(&mut seat, page);
        // Whatever the page had, it is found as the app starts, or once a turn has failed over it.
        looked += usize::from(!std::fs::read_dir(&seat.folder.0).unwrap().any(|it| it.unwrap().path().to_str().unwrap().contains("unreadable")));
        assert!(seat.open_with(None, true));
        assert_eq!(seat.words(), all, "page {page}");
        assert_eq!(seat.old()["core"], json!(1));
        for it in std::fs::read_dir(&seat.folder.0).unwrap() {
            let path = it.unwrap().path();
            if path.to_str().unwrap().contains("unreadable") {
                std::fs::remove_file(path).unwrap();
            }
        }
    }
    assert_eq!(looked, pages - 1);
}

#[test]
fn an_old_form_that_makes_no_sense_is_put_aside() {
    let mut seat = Seat::new("no sense");
    seat.hears("@maya", "hello", 1001);
    std::fs::write(seat.folder.file("old"), "{").unwrap();
    assert!(seat.open());
    assert_eq!(seat.words(), said(&[("@maya", &["hello"])]));
    assert_eq!(std::fs::read(seat.folder.file("old.unreadable-1001")).unwrap(), b"{");
    assert_eq!(seat.old()["threads"][0]["rows"][0]["b"], json!("hello"));
}

#[test]
fn what_is_deleted_is_soon_out_of_the_old_form() {
    let mut seat = Seat::new("forget");
    for body in ["one", "two", "three"] {
        seat.hears("@maya", body, 1001);
    }
    seat.device.turn(|core| chats_keep_old_form(core, 0));
    let bodies = |seat: &Seat| seat.old()["threads"][0]["rows"].as_array().unwrap().iter().map(|it| text(&it["b"]).to_owned()).collect::<Vec<_>>();
    let delete = |seat: &mut Seat| {
        seat.device.turn(|core| {
            let thread = chat_with(core, "@maya");
            let last = chat_rows(core, thread, 1)[0].id;
            assert!(chat_delete_row(core, last));
        });
    };
    delete(&mut seat);
    delete(&mut seat);
    assert_eq!(bodies(&seat).len(), 3);
    assert_eq!(seat.device.wake, Some(2001));
    seat.device.wait(1000, |_| {});
    assert_eq!(bodies(&seat), ["one"]);
    // Or at once, where the app is put away.
    delete(&mut seat);
    seat.device.turn(|core| chats_keep_old_form(core, 1_000_000));
    assert_eq!((bodies(&seat).len(), seat.device.wake), (0, None));
}

#[test]
fn a_page_that_ends_between_two_blocks_gives_out_no_number_twice() {
    let mut device = seat();
    device.turn(|core| chat_in(core, "@maya", "first", NOW, true, Some("a")));
    let heads = device.blocks().into_iter().find(|it| it.name == "heads").unwrap();
    device.turn(|core| chat_in(core, "@maya", "second", NOW + 1, true, Some("b")));
    let mut blocks = device.blocks();
    *blocks.iter_mut().find(|it| it.name == "heads").unwrap() = heads;
    device.turn(|core| {
        core.blocks = blocks;
        begin(core, None, None).unwrap();
        chat_in(core, "@maya", "third", NOW + 1, true, Some("c"));
        assert_eq!(held(core, "@maya").as_array().unwrap().iter().map(|it| text(&it[0])).collect::<Vec<_>>(), ["first", "second", "third"]);
        let thread = chat_with(core, "@maya");
        let mut kept: Vec<_> = core.chats.rows(thread).into_iter().map(|at| at.row.kept).collect();
        kept.dedup();
        assert_eq!(kept.len(), 3);
    });
}

#[test]
fn many_find_room_in_one_place() {
    for shelf in [in_memory(&mut Vec::new()).unwrap(), Desk::over(database::Database::over(Database::open(None, 0, false).unwrap(), None))] {
        let mut chats = Chats::on(shelf, 0, Marks::default());
        let t = chats.thread("@maya", 0);
        let mut times: Vec<i64> = (0..300).map(|n| n * 10_000).collect();
        // All between two that are here, from either end, and one after another at the same time.
        times.extend((1..900).map(|n| 1_500_000 + n));
        times.extend((1..900).map(|n| 1_409_999 - n));
        times.extend([1_200_000; 900]);
        for (n, &at) in times.iter().enumerate() {
            let row = chats.new_row(Row::said(&n.to_string(), at, false, ChatState::Received, None), 0);
            chats.insert(t, row);
        }
        let thread = chats.all[t].head.id;
        let stand: Vec<_> = chats.rows(thread).into_iter().map(|it| (it.row.at, it.row.id)).collect();
        assert_eq!(stand.len(), times.len());
        assert!(stand.is_sorted(), "by when they were written, and those of one time as they came");
    }
}

#[test]
fn a_time_no_calendar_has_does_no_harm() {
    let mut device = Device::new([]);
    device.now = 1_700_000_000_000;
    device.turn(|core| {
        chats_friends(core, vec!["maya"], vec!["maya"]);
        for at in [i64::MIN, i64::MAX, 0, -1] {
            let name = at.to_string();
            chat_in(core, "@maya", "now", at, true, Some(&name));
            chat_in(core, "@maya", "then", at, false, None);
            chat_out(core, "@maya", "mine", Some(at), Some(&format!("mine {at}")), None);
            chat_call(core, "@maya", "a call", at, false);
            chat_read_up_to(core, "@maya", at);
            chats_take_marks(core, vec![ChatSaid { name: "archived:@maya".into(), at }]);
            chat_keep_history(core, "@maya", vec![PastRow { body: "past".into(), at, out: false, mid: String::new(), kept: at }], Some(at));
        }
        let id = chat_with(core, "@maya");
        chat_mark(core, id, ChatMark::Archived, true);
        assert!(chat_rows(core, id, 0).iter().all(|row| row.at.abs() <= 8_640_000_000_000_000 + 9));
    });
}

#[test]
fn a_turn_that_fails_leaves_nothing_behind() {
    let folder = Folder::new("fails");
    let begin = |core: &mut Core| begin(core, Some(&folder.file("chats")), None).unwrap();
    let mut device = Device::new([]);
    device.turn(begin);
    device.turn(|core| chat_in(core, "@maya", "one", 5, true, None));
    let failed = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        device.turn(|core| {
            chat_in(core, "@maya", "two", 6, true, None);
            panic!("half way");
        })
    }));
    assert!(failed.is_err());
    drop(device);
    // Whoever runs it opens another.
    let mut device = Device::new([]);
    device.turn(begin);
    let chats = super::chats(&device.core, true).unwrap().chats;
    assert_eq!((chats.len(), chats[0].last.as_ref().unwrap().body.as_str()), (1, "one"));
}

#[test]
fn a_damaged_database_is_put_aside_and_a_newer_one_refused() {
    let folder = Folder::new("refused");
    let begin = |name: &str| Device::new([]).turn(|core| begin(core, Some(&folder.file(name)), None));
    let text = "no database, but long enough to be looked at as one".repeat(99);
    std::fs::write(folder.file("text"), &text).unwrap();
    assert_eq!(begin("text").ok(), Some(true));
    assert_eq!(std::fs::read_to_string(folder.file("text.unreadable-0")).unwrap(), text);

    assert_eq!(begin("newer").ok(), Some(true));
    rusqlite::Connection::open(folder.file("newer")).unwrap().pragma_update(None, "user_version", 99).unwrap();
    assert_eq!(begin("newer").err().unwrap().0, "it was written by a newer version");
    assert!(in_memory(&mut vec![Block { name: "rows-0".into(), bytes: Some(b"[".to_vec()) }]).is_err());
}

#[test]
fn the_form_before_is_written_again_after_a_while() {
    let mut seat = Seat::new("again");
    let mut again = |now: i64| {
        std::fs::remove_file(seat.folder.file("old")).unwrap();
        seat.device.now = now;
        seat.device.turn(|core| chats_keep_old_form(core, 100));
        let written = std::path::Path::new(&seat.folder.file("old")).exists();
        std::fs::write(seat.folder.file("old"), "").unwrap();
        written
    };
    // A clock put back is no reason to wait for it.
    assert_eq!([1099, 1100, 1150, 900, 950].map(&mut again), [false, true, false, true, false]);
}

/// Told by `cargo test --release -- --ignored --nocapture long_history`: what everyday turns take in a conversation of
/// 200,000 messages.
#[test]
#[ignore = "takes a while, and tells times rather than right from wrong"]
fn long_history() {
    let folder = Folder::new("long");
    let rows: Vec<_> = (0..200_000_i64)
        .map(|i| json!({"i": i + 1, "b": format!("message {i} of a long talk about this and that"), "t": i * 60_000, "o": i % 3 == 0, "s": if i % 3 == 0 { "delivered" } else { "received" }, "m": format!("{i:032x}"), "k": i * 60_000 + 5}))
        .collect();
    let old = json!({"next": 200_001, "threads": [{"id": 3, "a": "@maya", "m": 0, "ra": 199_999 * 60_000_i64, "rows": rows}]}).to_string();
    for file in [Some(folder.file("chats")), None] {
        let mut device = Device::new([]);
        device.now = 200_000 * 60_000;
        let mut took = |name: &str, times: u32, what: &mut dyn FnMut(&mut Core, i64)| {
            let began = std::time::Instant::now();
            for i in 0..times {
                device.now += 1000;
                device.turn(|core| what(core, i64::from(i)));
            }
            println!("{:>10} {name}: {:?}", if file.is_some() { "database" } else { "memory" }, began.elapsed() / times);
        };
        took("open", 1, &mut |core, _| {
            begin(core, file.as_deref(), None).unwrap();
        });
        took("friends", 1, &mut |core, _| {
            chats_friends(core, vec!["maya"], vec!["maya"]);
        });
        took("import", 1, &mut |core, _| assert!(take_in(core, old.as_bytes())));
        if file.is_some() {
            took("open again", 5, &mut |core, _| {
                begin(core, file.as_deref(), None).unwrap();
            });
            took("friends", 1, &mut |core, _| {
                chats_friends(core, vec!["maya"], vec!["maya"]);
            });
        }
        took("a message in", 200, &mut |core, i| {
            chat_in(core, "@maya", "something new", core.now, true, Some(&format!("in{i}")));
        });
        took("one from long ago", 200, &mut |core, i| {
            chat_in(core, "@maya", "something old", 5000 + i, false, Some(&format!("old{i}")));
        });
        took("a message out", 200, &mut |core, i| {
            chat_out(core, "@maya", "something said", None, Some(&format!("out{i}")), None);
        });
        took("a message in, and no log left behind", 50, &mut |core, i| {
            chat_in(core, "@maya", "something new", core.now, true, Some(&format!("last{i}")));
            core.chats.shelf.empty_log();
        });
        took("the newest 60", 50, &mut |core, _| assert_eq!(chat_rows(core, 3, 60).len(), 60));
        took("a handover of 300", 5, &mut |core, i| {
            let row = |n: i64| PastRow { body: format!("handed {n}"), at: n * 660_000 + i, out: false, mid: format!("h{i}-{n}"), kept: 0 };
            assert_eq!(chat_keep_history(core, "@maya", (0..300).map(row).collect(), None), 300);
        });
        took("all since an hour ago", 5, &mut |core, _| {
            assert!(!chats_history(core, None, Some(core.now - 3_600_000), None).is_empty());
        });
        took("export", 1, &mut |core, _| assert!(chats_export(core).len() > 1_000_000));
    }
}

#[test]
fn a_late_delivery_result_belongs_only_to_the_conversation_that_sent_it() {
    use standalone::{DeliveryStep, username_delivery};
    let samples: Vec<Value> = serde_json::from_str(include_str!("../../vectors/username_offer_v0166.json")).unwrap();
    for sample in samples {
        let [change, body, accepted, tries, returned, present, rows] = sample.as_array().unwrap().as_slice() else { panic!() };
        seat().turn(|core| {
            let address = "@bee";
            let id = chat_with(core, address);
            let offer = chat_offer(core, address, text(body).is_empty(), Some(2), None);
            assert_eq!(offer.as_ref().is_some_and(|o| o.thread == id), returned.as_bool().unwrap());
            let mut attempts = 0;
            if let Some(offer) = offer {
                assert_eq!(offer.every_us, 1_000_000);
                if change != "keep" {
                    chats_delete(core, vec![id]);
                    if change == "replace" {
                        assert_eq!(chat_with(core, address), id);
                    }
                }
                loop {
                    attempts += 1;
                    match username_delivery(accepted.as_bool().unwrap(), attempts, offer.tries) {
                        DeliveryStep::Retry => continue,
                        DeliveryStep::Failed => {
                            chat_not_sent(core, offer, text(body));
                        }
                        DeliveryStep::Sent => {}
                    }
                    break;
                }
            }
            assert_eq!(Some(attempts), tries.as_i64());
            assert_eq!(Some(core.chats.at(id).is_some()), present.as_bool());
            if let Some(n) = rows.as_u64() {
                assert_eq!(chat_rows(core, id, 0).len() as u64, n);
            }
        });
    }
}

#[test]
fn put_away_writes_small_changes_even_in_the_same_hour() {
    let mut seat = Seat::new("two-put-aways");
    seat.hears("@maya", "one", 1010);
    seat.device.turn(|core| chats_keep_old_form(core, 0));
    seat.hears("@maya", "two", 1020);
    seat.device.turn(|core| chats_keep_old_form(core, 3_600_000));
    assert_eq!(seat.old()["threads"][0]["rows"][1]["b"], "two");
    seat.device.turn(|core| chats_visible(core, false));
    seat.hears("@maya", "three", 1030);
    seat.device.turn(|core| chats_visible(core, true));
    seat.device.wait(6 * 60_000, |_| {});
    assert_eq!(seat.old()["threads"][0]["rows"][2]["b"], "three");
}

#[test]
fn a_large_copy_is_revisited_without_another_visibility_change() {
    let mut seat = Seat::new("delayed-large-copy");
    seat.hears("@maya", "first", 1001);
    seat.device.turn(|core| {
        chats_finish(core);
        core.chats.shelf.copy.written(core.now, 2_000_000);
    });
    seat.hears("@maya", "last", 1002);
    seat.device.turn(|core| chats_visible(core, false));
    assert_eq!(seat.old()["threads"][0]["rows"].as_array().unwrap().len(), 1);
    seat.device.turn(|core| chats_visible(core, true));
    seat.device.wait(3_600_000, |_| {});
    assert_eq!(seat.old()["threads"][0]["rows"][1]["b"], "last");
}

#[test]
fn durable_copy_an_import_must_checkpoint_before_saying_it_is_ours() {
    let folder = Folder::new("flush-before-replacement");
    let (file, old) = (folder.file("chats"), folder.file("old"));
    let text = left(2);
    std::fs::write(&old, &text).unwrap();
    let mut device = Device::new([]);
    // Enough for the input check, too little to bring the log into the main file.
    ROOM.set(Some(2 * text.len() as u64));
    let opening = device.turn(|core| chats_begin(core, Some(&file), Some(&old), 0, None, None, false));
    ROOM.set(None);
    assert_eq!(std::fs::read(&old).unwrap(), text);
    assert!(opening.unwrap().needs.is_some());
    assert!(device.turn(|core| begin(core, Some(&file), Some(&old))).unwrap());
    device.turn(|core| assert_eq!(chat_rows(core, 3, 0).len(), 2));
}
