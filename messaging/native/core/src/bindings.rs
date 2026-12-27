//! Writes the Dart side of every call (dart/lib/src/core.g.dart) from the same table that answers them. `cargo test`
//! fails where the file there is another than this would write; `make` writes it.
use crate::calls::{Call, Said, Way, all, contract};
use crate::running::questions;
use crate::wire::{Book, Record, Shape};
use std::collections::BTreeSet;
use std::fmt::Write;

/// Where the written file belongs, from this crate.
pub const DART: &str = "dart/lib/src/core.g.dart";

pub fn dart() -> String {
    let mut book = Book::new();
    let calls: Vec<_> = all().map(|call| (call, (call.shape)(&mut book))).collect();
    let questions: Vec<_> = questions().map(|question| (question, (question.shape)(&mut book))).collect();
    let (mut given, mut answered) = (BTreeSet::new(), BTreeSet::new());
    let meet = |(args, answer): &Said, given: &mut BTreeSet<_>, answered: &mut BTreeSet<_>| {
        args.iter().for_each(|(_, shape)| reach(shape, &book, given));
        reach(answer, &book, answered);
    };
    calls.iter().for_each(|(_, said)| meet(said, &mut given, &mut answered));
    // The other way about: the core gives, and is answered.
    for (_, (args, answer)) in &questions {
        args.iter().for_each(|(_, shape)| reach(shape, &book, &mut answered));
        answer.iter().for_each(|shape| reach(shape, &book, &mut given));
    }
    let mut to = format!(
        "// Written by `make`. Change it there.\n// ignore_for_file: type=lint\npart of '../uplink_core.dart';\n\nconst _contract = {:#010x};\n",
        contract()
    );
    for (name, record) in &book {
        named(&mut to, name, record, given.contains(name), answered.contains(name));
    }
    let (running, plain): (Vec<_>, Vec<_>) = calls.iter().enumerate().partition(|(_, (call, _))| call.way.runs());
    for (number, (call, said)) in plain {
        function(&mut to, number, call, said);
    }
    to.push_str(
        "\n/// What can be asked of a core that is running. Each is a turn of its own, in the order they are asked.\nextension Turns on Core {",
    );
    for (number, (call, said)) in running {
        function(&mut to, number, call, said);
    }
    to.push_str("}\n\n/// What a core that is running asks of whoever runs it. What throws an [Exception] could not be done.\nabstract interface class Host {");
    for (question, (args, answer)) in &questions {
        to.push('\n');
        doc(&mut to, question.doc);
        let gives = answer.as_ref().map_or("void".into(), |answer| format!("Future<{}>", kind(answer)));
        writeln!(to, "{gives} {}{};", camel(question.name), taken(args)).unwrap();
    }
    to.push_str("}\n\nFuture<void> _ask(Host host, int question, In i, Out o) async {\n  switch (question) {\n");
    for (number, (question, (args, answer))) in questions.iter().enumerate() {
        let each: Vec<_> =
            args.iter().map(|(name, shape)| if args.len() > 2 { format!("{}: {}", camel(name), read(shape)) } else { read(shape) }).collect();
        let asked = format!("host.{}({})", camel(question.name), each.join(", "));
        let line = answer.as_ref().map_or(asked.clone(), |answer| put(answer, &format!("(await {asked})")));
        writeln!(to, "    case {number}:\n      {line};").unwrap();
    }
    to.push_str("  }\n}\n");
    to
}

/// Every named type a shape holds, itself or further down.
fn reach(shape: &Shape, book: &Book, found: &mut BTreeSet<&'static str>) {
    match shape {
        Shape::List(of) | Shape::Maybe(of) => reach(of, book, found),
        Shape::Record(name) | Shape::Names(name) if found.insert(name) => {
            for shape in book[name].fields.iter().filter_map(|(_, shape, _)| shape.as_ref()) {
                reach(shape, book, found);
            }
        }
        _ => {}
    }
}

fn doc(to: &mut String, doc: &str) {
    for line in doc.lines() {
        writeln!(to, "///{line}").unwrap();
    }
}

/// A name as Dart writes one. What begins with a line, and is not for the app, begins with one there too.
fn camel(name: &str) -> String {
    if let Some(own) = name.strip_prefix('_') {
        return format!("_{}", camel(own));
    }
    let mut words = name.split('_');
    let first = words.next().unwrap_or_default();
    let rest = words.map(|word| word[..1].to_uppercase() + &word[1..]);
    first[..1].to_lowercase() + &first[1..] + &rest.collect::<String>()
}

fn named(to: &mut String, name: &str, record: &Record, given: bool, answered: bool) {
    to.push('\n');
    doc(to, record.doc);
    let mut names: Vec<_> = record.fields.iter().map(|(name, ..)| camel(name)).collect();
    if record.fields.iter().any(|(_, shape, _)| shape.is_none()) {
        writeln!(to, "enum {name} {{ {} }}", names.join(", ")).unwrap();
        return;
    }
    // A record getter named call makes dart2js emit forwarding methods for every call signature
    // in the app. Only the Dart field name changes; the wire still uses the same slots in order.
    for field in &mut names {
        if field == "call" {
            field.push_str("Value");
        }
    }
    writeln!(to, "typedef {name} = ({{").unwrap();
    let fields: Vec<_> = names.iter().zip(record.fields.iter().map(|(_, shape, about)| (shape.as_ref().unwrap(), about))).collect();
    for (field, (shape, about)) in &fields {
        for line in about.lines() {
            writeln!(to, "  ///{line}").unwrap();
        }
        writeln!(to, "  {} {field},", kind(shape)).unwrap();
    }
    to.push_str("});\n");
    if answered {
        let read: Vec<_> = fields.iter().map(|(field, (shape, _))| format!("{field}: {}", read(shape))).collect();
        writeln!(to, "{name} _read{name}(In i) => ({});", read.join(", ")).unwrap();
    }
    if given {
        writeln!(to, "void _put{name}(Out o, {name} v) {{").unwrap();
        for (field, (shape, _)) in &fields {
            writeln!(to, "  {};", put(shape, &format!("v.{field}"))).unwrap();
        }
        to.push_str("}\n");
    }
}

/// What a function takes, as Dart writes it. Two things in order are plain enough; more are named where it is called.
fn taken(args: &[(&str, Shape)]) -> String {
    if args.len() <= 2 {
        return format!("({})", args.iter().map(|(name, shape)| format!("{} {}", kind(shape), camel(name))).collect::<Vec<_>>().join(", "));
    }
    let must = |shape: &Shape| if matches!(shape, Shape::Maybe(_)) { "" } else { "required " };
    let each: Vec<_> = args.iter().map(|(name, shape)| format!("{}{} {}", must(shape), kind(shape), camel(name))).collect();
    format!("({{{}}})", each.join(", "))
}

fn function(to: &mut String, number: usize, call: &Call, (args, answer): &Said) {
    to.push('\n');
    doc(to, call.doc);
    let answered = kind(answer);
    let (gives, way) = match call.way {
        Way::Now => (answered, "_door.call"),
        Way::Aside => (format!("Future<{answered}>"), "_door.ask"),
        Way::Turn => (format!("Future<{answered}>"), "_turn"),
        Way::Watch | Way::Feed => (format!("Stream<{answered}>"), "_watch"),
    };
    let puts: Vec<_> = args.iter().map(|(name, shape)| put(shape, &camel(name))).collect();
    let writes = match puts.as_slice() {
        [] => "(o) {}".into(),
        [one] => format!("(o) => {one}"),
        many => format!("(o) {{\n      {};\n    }}", many.join(";\n      ")),
    };
    let reads = if *answer == Shape::Nothing { "(i) {}".into() } else { format!("(i) => {}", read(answer)) };
    writeln!(to, "{gives} {}{} => {way}({number}, {writes}, {reads});", camel(call.name), taken(args)).unwrap();
}

/// A shape as Dart names it.
fn kind(shape: &Shape) -> String {
    match shape {
        Shape::Nothing => "void".into(),
        Shape::Bool => "bool".into(),
        Shape::Int(_) => "int".into(),
        Shape::Float => "double".into(),
        Shape::Text => "String".into(),
        Shape::Bytes => "Uint8List".into(),
        Shape::Numbers("f64") => "List<double>".into(),
        Shape::Numbers(_) => "List<int>".into(),
        Shape::List(of) => format!("List<{}>", kind(of)),
        Shape::Maybe(of) => format!("{}?", kind(of)),
        Shape::Record(name) | Shape::Names(name) => (*name).into(),
    }
}

/// The Dart that reads one from `i`.
fn read(shape: &Shape) -> String {
    match shape {
        Shape::Nothing => "null".into(),
        Shape::Bool => "i.flag()".into(),
        Shape::Int(size) => format!("i.{size}()"),
        Shape::Float => "i.f64()".into(),
        Shape::Text => "i.text()".into(),
        Shape::Bytes => "i.bytes()".into(),
        Shape::Numbers(size) => format!("i.{size}s()"),
        // In the caller's own words and not through a function of any type: Dart would look at the type of every one, and of a
        // record that costs more than reading it.
        Shape::List(of) => format!("[for (var n = i.u32(); n > 0; n--) {}]", read(of)),
        Shape::Maybe(of) => format!("i.maybe(() => {})", read(of)),
        Shape::Names(name) => format!("{name}.values[i.u8()]"),
        Shape::Record(name) => format!("_read{name}(i)"),
    }
}

/// The Dart that writes `what` to `o`.
fn put(shape: &Shape, what: &str) -> String {
    match shape {
        Shape::Nothing => "null".into(),
        Shape::Bool => format!("o.flag({what})"),
        Shape::Int(size) => format!("o.{size}({what})"),
        Shape::Float => format!("o.f64({what})"),
        Shape::Text => format!("o.text({what})"),
        Shape::Bytes => format!("o.bytes({what})"),
        Shape::Numbers(size) => format!("o.{size}s({what})"),
        // An answer still to come is asked for once.
        Shape::List(of) if what.contains('(') || what.contains(' ') => format!("o.list({what}, (v) => {})", put(of, "v")),
        Shape::List(of) => {
            let n = format!("n{}", what.matches('[').count());
            format!("o.each({what}.length, ({n}) => {})", put(of, &format!("{what}[{n}]")))
        }
        Shape::Maybe(of) => format!("o.maybe({what}, (v) => {})", put(of, "v")),
        Shape::Names(_) => format!("o.u8({what}.index)"),
        Shape::Record(name) => format!("_put{name}(o, {what})"),
    }
}

/// What Dart would refuse in what was written: two functions of one name, or a value named as something every enum has.
/// `dart analyze` in the app never looks in here, so nothing else would say it before a test or the app is built.
pub fn refused(dart: &str) -> Vec<String> {
    let mut names = BTreeSet::new();
    let mut found = Vec::new();
    for line in dart.lines().filter(|l| !l.starts_with([' ', '/', '}'])) {
        if let Some((name, values)) = line.strip_prefix("enum ").and_then(|l| l.split_once('{')) {
            let has = |v: &&str| matches!(*v, "index" | "values" | "name" | "hashCode" | "runtimeType");
            found.extend(values.split([',', '}']).map(str::trim).filter(has).map(|v| format!("{}.{v}", name.trim())));
        } else if line.contains("=>")
            && let Some(name) = line.split_once('(').and_then(|(before, _)| before.split(' ').next_back())
            && !names.insert(name)
        {
            found.push(format!("{name}()"));
        }
    }
    found
}

#[cfg(test)]
mod tests {
    #[test]
    fn what_dart_would_refuse_is_named() {
        let twice = "bool one(String a) => _door.call(1);\nString one() => _door.call(2);\nenum Kind { text, index }";
        assert_eq!(super::refused(twice), ["one()", "Kind.index"]);
        assert_eq!(super::refused(&super::dart()), [""; 0]);
    }

    #[test]
    fn dart_records_have_no_callable_getter() {
        use super::{Record, Shape, named};
        let mut dart = String::new();
        let record = Record { doc: "", fields: vec![("call", Some(Shape::Bool), "")] };
        named(&mut dart, "Plan", &record, true, true);
        assert!(dart.contains("bool callValue,"));
        assert!(dart.contains("callValue: i.flag()"));
        assert!(dart.contains("o.flag(v.callValue)"));
        let choices = Record { doc: "", fields: vec![("call", None, "")] };
        named(&mut dart, "Choice", &choices, false, false);
        assert!(dart.contains("enum Choice { call }"));
    }

    #[test]
    fn the_dart_side_is_the_one_written_from_this() {
        let there = std::fs::read_to_string(super::DART).unwrap_or_default();
        assert!(there == super::dart(), "dart/lib/src/core.g.dart is out of date: run `make`");
    }
}
