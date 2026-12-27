//! JSON as Dart has it, for what is signed or kept by its exact text: a map keeps the order it was written in, a whole
//! number stays one, and a text may hold half a letter, as Dart's can.
#![allow(dead_code)] // until the parts it is for are here
use crate::text::units;
use std::borrow::Cow;
use std::collections::HashMap;
use std::fmt::Write;
use zeroize::{Zeroize, Zeroizing};

#[derive(Clone, Debug, Default, PartialEq)]
pub enum Json {
    #[default]
    Null,
    Bool(bool),
    Int(i64),
    Real(f64),
    Text(String),
    /// A text with half a letter in it, by its UTF-16 units: one was cut in the middle of an emoji.
    Halves(Vec<u16>),
    List(Vec<Json>),
    Map(Map),
}

/// What a map holds, in the order it was written.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Map(pub Vec<(String, Json)>);

/// How deep lists and maps may lie in one another. Nothing of the app's goes past eight.
const DEEPEST: usize = 128;

/// A string as it stands, other values in JSON notation.
pub(crate) fn said(one: &Json) -> String {
    one.text().map_or_else(|| one.to_string(), Into::into)
}

/// Leave the map unchanged when there is no value.
pub(crate) fn put(out: &mut Map, key: &str, one: Option<impl Into<Json>>) {
    if let Some(one) = one {
        out.set(key, one);
    }
}

impl Json {
    /// None for what is no JSON.
    pub fn read(text: &str) -> Option<Self> {
        let mut from = Reader { text, at: 0 };
        let it = from.value(0)?;
        from.skip_gaps();
        (from.at == text.len()).then_some(it)
    }

    pub fn is_null(&self) -> bool {
        *self == Self::Null
    }
    pub fn bool(&self) -> Option<bool> {
        if let Self::Bool(it) = self { Some(*it) } else { None }
    }
    pub fn int(&self) -> Option<i64> {
        if let Self::Int(it) = self { Some(*it) } else { None }
    }
    /// Any number.
    pub fn real(&self) -> Option<f64> {
        match self {
            Self::Int(it) => Some(*it as f64),
            Self::Real(it) => Some(*it),
            _ => None,
        }
    }
    /// Any number, without what comes after its point. None for one too great to be held, as `1e999`.
    pub fn whole(&self) -> Option<i64> {
        self.int().or_else(|| self.real().filter(|it| it.is_finite()).map(|it| it as i64))
    }
    /// Whether it is the number one, as what is sent says that something is so.
    pub fn is_one(&self) -> bool {
        self.real() == Some(1.0)
    }
    /// A text, with � for half a letter.
    pub fn text(&self) -> Option<Cow<'_, str>> {
        match self {
            Self::Text(it) => Some(Cow::Borrowed(it)),
            Self::Halves(it) => Some(Cow::Owned(String::from_utf16_lossy(it))),
            _ => None,
        }
    }
    /// String interpolation of a decoded value, including nested lists and maps.
    pub(crate) fn displayed(&self) -> String {
        match self {
            Json::List(values) => format!("[{}]", values.iter().map(Self::displayed).collect::<Vec<_>>().join(", ")),
            Json::Map(m) => format!("{{{}}}", m.0.iter().map(|(k, v)| format!("{k}: {}", v.displayed())).collect::<Vec<_>>().join(", ")),
            _ => said(self),
        }
    }
    /// A text with no half letter in it.
    pub fn str(&self) -> Option<&str> {
        if let Self::Text(it) = self { Some(it) } else { None }
    }
    pub fn list(&self) -> Option<&[Self]> {
        if let Self::List(it) = self { Some(it) } else { None }
    }
    pub fn map(&self) -> Option<&Map> {
        if let Self::Map(it) = self { Some(it) } else { None }
    }
    /// The map it is, or an empty one for anything else.
    pub fn into_map(self) -> Map {
        if let Self::Map(it) = self { it } else { Map::default() }
    }
    /// What a map holds, each under its name, in order; nothing for anything but a map.
    pub fn members(&self) -> &[(String, Self)] {
        self.map().map_or(&[], |it| &it.0)
    }
    /// The fields a reader does not handle, kept in their original order.
    pub(crate) fn rest(&self, known: &[&str]) -> Map {
        Map(self.members().iter().filter(|(key, _)| !known.contains(&key.as_str())).cloned().collect())
    }
    /// What a map holds under `key`; none for anything but a map.
    pub fn get(&self, key: &str) -> Option<&Self> {
        self.map()?.get(key)
    }
    /// The text there, if it is one with no half letter in it.
    pub fn get_str(&self, key: &str) -> Option<&str> {
        self.get(key)?.str()
    }
    /// The text there, with � for half a letter.
    pub fn get_text(&self, key: &str) -> Option<String> {
        Some(self.get(key)?.text()?.into_owned())
    }
    /// The text there, or that nothing is said there. None at all where something else is.
    pub fn maybe_str(&self, key: &str) -> Option<Option<String>> {
        match self.get(key) {
            None | Some(Self::Null) => Some(None),
            Some(one) => Some(Some(one.str()?.into())),
        }
    }

    /// A map with one more in it, where there is one.
    #[must_use]
    pub fn and(mut self, key: &str, one: Option<impl Into<Self>>) -> Self {
        if let (Self::Map(all), Some(one)) = (&mut self, one) {
            all.set(key, one);
        }
        self
    }

    /// As Dart's `jsonEncode` writes it, letter for letter.
    pub fn write(&self, to: &mut String) {
        match self {
            Self::Null => to.push_str("null"),
            Self::Bool(it) => to.push_str(if *it { "true" } else { "false" }),
            Self::Int(it) => write!(to, "{it}").expect("room"),
            Self::Real(it) => to.push_str(&real(*it)),
            Self::Text(it) => quote(it, to),
            Self::Halves(it) => {
                to.push('"');
                for letter in char::decode_utf16(it.iter().copied()) {
                    match letter {
                        Ok(it) => escape(it, to),
                        Err(half) => write!(to, "\\u{:04x}", half.unpaired_surrogate()).expect("room"),
                    }
                }
                to.push('"');
            }
            Self::List(all) => {
                to.push('[');
                for (i, one) in all.iter().enumerate() {
                    if i > 0 {
                        to.push(',');
                    }
                    one.write(to);
                }
                to.push(']');
            }
            Self::Map(it) => it.write(to),
        }
    }

    /// The text of it where it holds a secret: wiped once it was used, and given its whole room at once, since a text that
    /// grows leaves what it had so far behind in memory.
    pub fn secret(&self) -> Zeroizing<String> {
        let mut to = Zeroizing::new(String::with_capacity(self.room()));
        self.write(&mut to);
        to
    }

    /// How long its text is at the most.
    fn room(&self) -> usize {
        let of = |text: &str| 2 + text.bytes().map(|c| if c < b' ' || c == b'"' || c == b'\\' { 6 } else { 1 }).sum::<usize>();
        match self {
            Self::Null | Self::Bool(_) => 5,
            Self::Int(_) | Self::Real(_) => 32,
            Self::Text(it) => of(it),
            Self::Halves(it) => 2 + 6 * it.len(),
            Self::List(all) => 2 + all.iter().map(|one| one.room() + 1).sum::<usize>(),
            Self::Map(it) => 2 + it.0.iter().map(|(key, one)| of(key) + one.room() + 2).sum::<usize>(),
        }
    }

    /// The same with every map in it sorted by its keys, as what is signed is written.
    #[must_use]
    pub fn sorted(&self) -> Self {
        match self {
            Self::List(all) => Self::List(all.iter().map(Self::sorted).collect()),
            Self::Map(it) => {
                let mut all: Vec<_> = it.0.iter().map(|(key, one)| (key.clone(), one.sorted())).collect();
                all.sort_by(|a, b| units::order(&a.0, &b.0));
                Self::Map(Map(all))
            }
            _ => self.clone(),
        }
    }
}

/// Every text in it is overwritten, before the memory it was in is given back.
impl Zeroize for Json {
    fn zeroize(&mut self) {
        match self {
            Self::Text(it) => it.zeroize(),
            Self::Halves(it) => it.zeroize(),
            Self::List(all) => all.iter_mut().for_each(Zeroize::zeroize),
            Self::Map(it) => it.0.iter_mut().for_each(|(_, one)| one.zeroize()),
            Self::Null | Self::Bool(_) | Self::Int(_) | Self::Real(_) => {}
        }
    }
}

/// The text of it.
impl std::fmt::Display for Json {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let mut to = String::new();
        self.write(&mut to);
        f.write_str(&to)
    }
}

impl Map {
    pub fn get(&self, key: &str) -> Option<&Json> {
        self.0.iter().find(|(name, _)| name == key).map(|(_, one)| one)
    }
    /// Puts `one` where `key` was, or at the end.
    pub fn set(&mut self, key: &str, one: impl Into<Json>) {
        match self.0.iter_mut().find(|(name, _)| name == key) {
            Some(had) => had.1 = one.into(),
            None => self.0.push((key.into(), one.into())),
        }
    }
    pub fn remove(&mut self, key: &str) -> Option<Json> {
        let at = self.0.iter().position(|(name, _)| name == key)?;
        Some(self.0.remove(at).1)
    }
    fn write(&self, to: &mut String) {
        to.push('{');
        for (i, (key, one)) in self.0.iter().enumerate() {
            if i > 0 {
                to.push(',');
            }
            quote(key, to);
            to.push(':');
            one.write(to);
        }
        to.push('}');
    }
}

/// `json!({"v": 1, "to": name})`: each value is anything that can be a [`Json`].
#[macro_export]
macro_rules! json {
    ({$($key:literal: $one:expr),* $(,)?}) => {
        $crate::json::Json::Map($crate::json::Map(vec![$(($key.into(), $crate::json::Json::from($one))),*]))
    };
    ([$($one:expr),* $(,)?]) => { $crate::json::Json::List(vec![$($crate::json::Json::from($one)),*]) };
}

macro_rules! from {
    ($($t:ty => $as:expr),* $(,)?) => {$(
        impl From<$t> for Json {
            fn from(it: $t) -> Self {
                $as(it)
            }
        }
    )*};
}
from!(bool => Self::Bool, i64 => Self::Int, f64 => Self::Real, String => Self::Text, Map => Self::Map, &str => |it: &str| Self::Text(it.into()));

impl<T: Into<Json>> From<Option<T>> for Json {
    fn from(it: Option<T>) -> Self {
        it.map_or(Self::Null, Into::into)
    }
}

impl<T: Into<Json>> From<Vec<T>> for Json {
    fn from(all: Vec<T>) -> Self {
        Self::List(all.into_iter().map(Into::into).collect())
    }
}

/// A number as Dart says it: the fewest digits that are it and no other, with an exponent from 1e21 up and under 1e-6.
fn real(it: f64) -> String {
    let said = format!("{it:e}");
    let Some((digits, power)) = said.split_once('e').and_then(|(digits, power)| Some((digits, power.parse::<i32>().ok()?))) else {
        // Not a number, or without end, which no JSON holds.
        return "null".into();
    };
    if (-6..21).contains(&power) {
        let plain = it.to_string();
        if plain.contains('.') { plain } else { plain + ".0" }
    } else {
        format!("{digits}e{}{}", if power < 0 { '-' } else { '+' }, power.abs())
    }
}

fn quote(text: &str, to: &mut String) {
    to.push('"');
    text.chars().for_each(|c| escape(c, to));
    to.push('"');
}

fn escape(c: char, to: &mut String) {
    match c {
        '"' => to.push_str("\\\""),
        '\\' => to.push_str("\\\\"),
        '\u{8}' => to.push_str("\\b"),
        '\u{c}' => to.push_str("\\f"),
        '\n' => to.push_str("\\n"),
        '\r' => to.push_str("\\r"),
        '\t' => to.push_str("\\t"),
        '\0'..' ' => write!(to, "\\u{:04x}", u32::from(c)).expect("room"),
        _ => to.push(c),
    }
}

struct Reader<'a> {
    text: &'a str,
    at: usize,
}

impl Reader<'_> {
    fn peek(&self) -> Option<u8> {
        self.text.as_bytes().get(self.at).copied()
    }
    fn skip_gaps(&mut self) {
        while matches!(self.peek(), Some(b' ' | b'\n' | b'\r' | b'\t')) {
            self.at += 1;
        }
    }
    fn take(&mut self, what: &str) -> Option<()> {
        self.text.as_bytes()[self.at..].starts_with(what.as_bytes()).then(|| self.at += what.len())
    }

    fn value(&mut self, deep: usize) -> Option<Json> {
        if deep > DEEPEST {
            return None;
        }
        self.skip_gaps();
        match self.peek()? {
            b'n' => self.take("null").map(|()| Json::Null),
            b't' => self.take("true").map(|()| Json::Bool(true)),
            b'f' => self.take("false").map(|()| Json::Bool(false)),
            b'"' => self.string(),
            b'[' => self.list(deep),
            b'{' => self.map(deep),
            _ => self.number(),
        }
    }

    fn list(&mut self, deep: usize) -> Option<Json> {
        self.at += 1;
        let mut all = Vec::new();
        self.skip_gaps();
        if self.take("]").is_some() {
            return Some(Json::List(all));
        }
        loop {
            all.push(self.value(deep + 1)?);
            self.skip_gaps();
            if self.take(",").is_none() {
                return self.take("]").map(|()| Json::List(all));
            }
        }
    }

    fn map(&mut self, deep: usize) -> Option<Json> {
        self.at += 1;
        let mut all = Map::default();
        // Where each key is, once there are so many that looking through them all would tell.
        let mut index: HashMap<String, usize> = HashMap::new();
        self.skip_gaps();
        if self.take("}").is_some() {
            return Some(Json::Map(all));
        }
        loop {
            self.skip_gaps();
            if self.peek()? != b'"' {
                return None;
            }
            let key = self.string()?.text()?.into_owned();
            self.skip_gaps();
            self.take(":")?;
            let one = self.value(deep + 1)?;
            // Of two under one key the later counts, in the place of the first.
            if all.0.len() < 16 {
                all.set(&key, one);
            } else {
                if index.is_empty() {
                    index = all.0.iter().enumerate().map(|(i, (key, _))| (key.clone(), i)).collect();
                }
                if let Some(&at) = index.get(&key) {
                    all.0[at].1 = one;
                } else {
                    index.insert(key.clone(), all.0.len());
                    all.0.push((key, one));
                }
            }
            self.skip_gaps();
            if self.take(",").is_none() {
                return self.take("}").map(|()| Json::Map(all));
            }
        }
    }

    fn number(&mut self) -> Option<Json> {
        let start = self.at;
        let digits = |from: &mut Self| {
            let start = from.at;
            while matches!(from.peek(), Some(b'0'..=b'9')) {
                from.at += 1;
            }
            (from.at > start).then_some(start)
        };
        let _ = self.take("-");
        let whole = digits(self)?;
        if self.at - whole > 1 && self.text.as_bytes()[whole] == b'0' {
            return None;
        }
        let mut is_whole = true;
        if self.take(".").is_some() {
            digits(self)?;
            is_whole = false;
        }
        if self.take("e").or_else(|| self.take("E")).is_some() {
            let _ = self.take("+").or_else(|| self.take("-"));
            digits(self)?;
            is_whole = false;
        }
        let said = &self.text[start..self.at];
        // Too large for a whole number, Dart has it as the nearest it can.
        let int = if is_whole { said.parse().ok() } else { None };
        int.map(Json::Int).or_else(|| said.parse().ok().filter(|it: &f64| it.is_finite()).map(Json::Real))
    }

    fn string(&mut self) -> Option<Json> {
        self.at += 1;
        let start = self.at;
        loop {
            match self.peek()? {
                b'"' => {
                    self.at += 1;
                    return Some(Json::Text(self.text[start..self.at - 1].into()));
                }
                b'\\' => break,
                0..b' ' => return None,
                _ => self.at += 1,
            }
        }
        let mut text = self.text[start..self.at].to_owned();
        // The first half of a letter, which the next escape may finish.
        let mut high: Option<u16> = None;
        // The units, from the first half that stayed one.
        let mut halves: Option<Vec<u16>> = None;
        loop {
            let from = self.at;
            while !matches!(self.peek()?, b'"' | b'\\' | 0..b' ') {
                self.at += 1;
            }
            let run = &self.text[from..self.at];
            let unit = match self.peek()? {
                0..b' ' => return None,
                b'"' => {
                    self.at += 1;
                    None
                }
                _ => Some(self.escaped()?),
            };
            if !run.is_empty() {
                if let Some(half) = high.take() {
                    halves.get_or_insert_with(|| text.encode_utf16().collect()).push(half);
                }
                push(&mut text, &mut halves, run);
            }
            let Some(unit) = unit else {
                if let Some(half) = high {
                    halves.get_or_insert_with(|| text.encode_utf16().collect()).push(half);
                }
                return Some(halves.map_or(Json::Text(text), Json::Halves));
            };
            if let Some(half) = high.take() {
                if let Some(Ok(letter)) = char::decode_utf16([half, unit]).next() {
                    push(&mut text, &mut halves, letter.encode_utf8(&mut [0; 4]));
                    continue;
                }
                halves.get_or_insert_with(|| text.encode_utf16().collect()).push(half);
            }
            match unit {
                0xd800..0xdc00 => high = Some(unit),
                0xdc00..0xe000 => halves.get_or_insert_with(|| text.encode_utf16().collect()).push(unit),
                _ => push(&mut text, &mut halves, char::from_u32(u32::from(unit))?.encode_utf8(&mut [0; 4])),
            }
        }
    }

    /// What stands after a backslash.
    fn escaped(&mut self) -> Option<u16> {
        let what = *self.text.as_bytes().get(self.at + 1)?;
        self.at += 2;
        Some(u16::from(match what {
            b'"' | b'\\' | b'/' => what,
            b'b' => 8,
            b'f' => 12,
            b'n' => 10,
            b'r' => 13,
            b't' => 9,
            b'u' => {
                let four = self.text.as_bytes().get(self.at..self.at + 4)?;
                self.at += 4;
                return four.iter().try_fold(0, |n, digit| Some(n << 4 | (*digit as char).to_digit(16)? as u16));
            }
            _ => return None,
        }))
    }
}

fn push(text: &mut String, halves: &mut Option<Vec<u16>>, more: &str) {
    match halves {
        Some(units) => units.extend(more.encode_utf16()),
        None => text.push_str(more),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn again(text: &str) -> Option<String> {
        Json::read(text).map(|it| it.to_string())
    }

    #[test]
    fn a_number_without_end_is_no_whole_one() {
        let whole = |text| Json::read(text).and_then(|it| it.whole());
        assert_eq!(["7", "7.9", "-7.9", "1e999", "-1e999", "true"].map(whole), [Some(7), Some(7), Some(-7), None, None, None]);
    }

    /// Each as Dart's `jsonEncode(jsonDecode(text))` gives it.
    #[test]
    fn it_is_written_as_dart_writes_it() {
        for (text, said) in [
            (" { \"b\" : [ 1 , -2.50 , true , null ] , \"a\" : { } } ", "{\"b\":[1,-2.5,true,null],\"a\":{}}"),
            ("{\"a\":1,\"b\":2,\"a\":3}", "{\"a\":3,\"b\":2}"),
            (r#""\u00e9\/\"\\\b\f\n\r\t\u0001\u007f é🚀 \ud83d\ude80""#, "\"é/\\\"\\\\\\b\\f\\n\\r\\t\\u0001\u{7f} é🚀 🚀\""),
            (r#""cut \ud83d""#, r#""cut \ud83d""#),
            (r#""\ude80\ud83d and \ud83d\ude80 on \ud83dA""#, r#""\ude80\ud83d and 🚀 on \ud83dA""#),
            (r#""\ud83d\ud83d\ude80""#, r#""\ud83d🚀""#),
            ("9223372036854775807", "9223372036854775807"),
            ("9223372036854775808", "9223372036854776000.0"),
            ("-9223372036854775809", "-9223372036854776000.0"),
            ("123456789012345680000", "123456789012345680000.0"),
            ("1234567890123456.7", "1234567890123456.8"),
            ("0.00001234", "0.00001234"),
            ("1e3", "1000.0"),
            ("1e20", "100000000000000000000.0"),
            ("1e21", "1e+21"),
            ("0.000001", "0.000001"),
            ("0.00000015", "1.5e-7"),
            ("-1.5e-9", "-1.5e-9"),
            ("5e-324", "5e-324"),
            ("1.7976931348623157e308", "1.7976931348623157e+308"),
            ("-0", "0"),
            ("-0.0", "-0.0"),
        ] {
            assert_eq!(again(text).as_deref(), Some(said), "{text}");
        }
    }

    #[test]
    fn what_is_no_json_is_none() {
        for text in
            ["", "01", "1.", ".5", "+1", "[1,]", "{\"a\"}", "{a:1}", "nul", "\"a", "\"\n\"", "\"\\x\"", "\"\\u12g4\"", "1 2", "1e999", "[", "é"]
        {
            assert_eq!(Json::read(text), None, "{text}");
        }
        assert_eq!(Json::read(&"[".repeat(100_000)), None);
    }

    #[test]
    fn a_large_map_keeps_its_order_and_the_later_of_two() {
        let mut text: Vec<_> = (0..1000).map(|i| format!("\"k{i}\":{i}")).collect();
        text.push("\"k500\":-1".into());
        let it = Json::read(&format!("{{{}}}", text.join(","))).unwrap();
        assert_eq!((it.map().unwrap().0.len(), it.get("k500").unwrap().int()), (1000, Some(-1)));
        assert_eq!(it.map().unwrap().0[500].0, "k500");
    }

    /// By UTF-16, in which an emoji comes before some letters that Rust puts it after.
    #[test]
    fn it_is_sorted_as_dart_sorts() {
        let it = Json::read("{\"\u{ff5e}\":1,\"🚀\":{\"b\":1,\"a\":2},\"z\":3}").unwrap();
        assert_eq!(it.sorted().to_string(), "{\"z\":3,\"🚀\":{\"a\":2,\"b\":1},\"\u{ff5e}\":1}");
        assert_eq!(json!({"v": 1, "to": "maya", "all": vec!["a", "b"]}).to_string(), "{\"v\":1,\"to\":\"maya\",\"all\":[\"a\",\"b\"]}");
    }
}
