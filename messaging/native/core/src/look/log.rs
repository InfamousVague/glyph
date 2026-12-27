//! Results shown on the developer page. A bad field rejects the whole new report.
use super::usage::log_words;
use crate::json::Json;
use crate::text::units;
use crate::time::DAY;
use crate::{calls, wire};
use std::collections::HashMap;

wire! {
    pub struct LogCase {pub name:String,pub outcome:String,pub ms:i64,pub error:Option<String>}
    pub struct LogFile {pub path:String,pub area:String,pub tests:Vec<LogCase>,pub passed:u32,pub failed:u32,pub skipped:u32}
    pub struct LogArea {pub name:String,pub files:Vec<u32>,pub failed:u32,pub passed:u32,pub skipped:u32}
    pub struct LogSuite {
        pub id:String,pub at:String,pub commit:String,pub version:String,pub dirty:bool,pub ms:i64,
        pub files:Vec<LogFile>,pub areas:Vec<LogArea>,pub passed:u32,pub failed:u32,pub skipped:u32,
    }
}

fn words(raw: &Json, max: u32) -> Option<String> {
    log_words(&raw.text()?, max)
}
fn duration(raw: &Json, max: i64) -> Option<i64> {
    raw.int().filter(|ms| (0..=max).contains(ms))
}
fn suite(id: &str, raw: &Json) -> Option<LogSuite> {
    let short = |key: &str| match raw.get(key) {
        None | Some(Json::Null) => Some(String::new()),
        Some(v) => words(v, 64),
    };
    let dirty = match raw.get("dirty") {
        None | Some(Json::Null) => false,
        Some(v) => v.bool()?,
    };
    let mut suite = LogSuite {
        id: id.into(),
        at: words(raw.get("at")?, 64)?,
        commit: short("commit")?,
        version: short("version")?,
        dirty,
        ms: duration(raw.get("ms")?, 7 * DAY)?,
        files: vec![],
        areas: vec![],
        passed: 0,
        failed: 0,
        skipped: 0,
    };
    let mut areas = HashMap::new();
    let files = raw.get("files")?.list()?;
    if files.len() > 10_000 {
        return None;
    }
    let mut count = 0;
    for f in files {
        let tests = f.get("tests")?.list()?;
        count += tests.len();
        if count > 100_000 {
            return None;
        }
        let mut file =
            LogFile { path: words(f.get("path")?, 300)?, area: words(f.get("area")?, 64)?, tests: vec![], passed: 0, failed: 0, skipped: 0 };
        for t in tests {
            let [name, status, ms, extra @ ..] = t.list()? else { return None };
            let error = match extra {
                [] => None,
                [text] => Some(words(text, 1000)?),
                _ => return None,
            };
            let outcome = match status.str()? {
                "p" => {
                    file.passed += 1;
                    "passed"
                }
                "f" => {
                    file.failed += 1;
                    "failed"
                }
                "s" => {
                    file.skipped += 1;
                    "skipped"
                }
                _ => return None,
            };
            file.tests.push(LogCase { name: words(name, 1000)?, outcome: outcome.into(), ms: duration(ms, DAY)?, error });
        }
        let area =
            areas.entry(file.area.clone()).or_insert_with(|| LogArea { name: file.area.clone(), files: vec![], passed: 0, failed: 0, skipped: 0 });
        area.passed += file.passed;
        area.failed += file.failed;
        area.skipped += file.skipped;
        area.files.push(suite.files.len() as u32);
        suite.files.push(file);
    }
    for mut area in areas.into_values() {
        area.files.sort_by(|&a, &b| {
            let (a, b) = (&suite.files[a as usize], &suite.files[b as usize]);
            (a.failed == 0).cmp(&(b.failed == 0)).then_with(|| units::order(&a.path, &b.path))
        });
        suite.passed += area.passed;
        suite.failed += area.failed;
        suite.skipped += area.skipped;
        suite.areas.push(area);
    }
    suite.areas.sort_by(|a, b| (a.failed == 0).cmp(&(b.failed == 0)).then_with(|| units::order(&a.name, &b.name)));
    Some(suite)
}

calls! {
    now {
        /// Keep file order for the source list. The displayed areas and their files have failures first.
        pub fn developer_results(text:&str)->Option<Vec<LogSuite>> {
            if text.len()>4<<20 {return None;}
            let raw=Json::read(text)?;
            if !raw.get("v")?.is_one() {return None;}
            let mut results=vec![];
            for id in ["e2e","unit"] {
                if let Some(one)=raw.get(id).filter(|s|!s.is_null()) {results.push(suite(id,one)?);}
            }
            Some(results)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn failing_first_or_no_new_results() {
        let text = r#"{"v":1,"unit":{"at":"2026-12-01","ms":7,"files":[{"path":"a","area":"a","tests":[["ok","p",0]]},{"path":"b","area":"z","tests":[["x\u202ey","f",7]]}]}}"#;
        let got = developer_results(text).unwrap().pop().unwrap();
        assert_eq!(got.areas[0].name, "z");
        assert_eq!(got.files[1].tests[0].name, "xy");
        assert!(developer_results(&text.replace("\"p\"", "\"?\"")).is_none());
    }
}
