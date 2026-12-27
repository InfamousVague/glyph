//! The small programs a pack may have: one expression after another on a stack, with no calls, no jumps and no way to
//! anything outside. Each is checked whole before it is taken, so that running it can't fail: it takes as many steps as it
//! has, and no value is ever longer than so much.
use super::words::is_plain;
use crate::json::Json;
use crate::text::units;

const STEPS: usize = 64;
/// The longest a value may be, and the longest one written in a program.
const TEXT: usize = 2000;
const WRITTEN: usize = 200;
/// The greatest number: the product of two is still a whole one everywhere.
const NUMBER: i64 = 90_000_000;

#[derive(Clone, Debug, PartialEq)]
pub enum Value {
    Text(String),
    Number(i64),
    Flag(bool),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Kind {
    Text,
    Number,
    Flag,
}

impl Value {
    pub fn kind(&self) -> Kind {
        match self {
            Self::Text(_) => Kind::Text,
            Self::Number(_) => Kind::Number,
            Self::Flag(_) => Kind::Flag,
        }
    }
    /// One as a pack writes it; none for what is no value, or too great a one.
    pub fn read(it: &Json) -> Option<Self> {
        match it {
            Json::Bool(it) => Some(Self::Flag(*it)),
            Json::Int(it) => (-NUMBER..=NUMBER).contains(it).then_some(Self::Number(*it)),
            Json::Text(it) => (units::length(it) <= WRITTEN && is_plain(&format!("x{it}x"), false)).then(|| Self::Text(it.clone())),
            _ => None,
        }
    }
    /// As it is shown.
    pub fn said(&self) -> String {
        match self {
            Self::Text(it) => it.clone(),
            Self::Number(it) => it.to_string(),
            Self::Flag(it) => it.to_string(),
        }
    }
    /// The same within what a value may be.
    pub(super) fn held(self) -> Self {
        match self {
            Self::Number(it) => Self::Number(it.clamp(-NUMBER, NUMBER)),
            Self::Text(it) if units::length(&it) > TEXT => Self::Text(units::cut(&it, TEXT).into()),
            _ => self,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
enum Step {
    Put(Value),
    /// The value of that name.
    Read(String),
    Do(&'static str),
}

const ONE: &[Kind] = &[Kind::Text];
const TEXTS: &[Kind] = &[Kind::Text, Kind::Text];
const NUMBERS: &[Kind] = &[Kind::Number, Kind::Number];
const FLAGS: &[Kind] = &[Kind::Flag, Kind::Flag];

/// What can be done, to values of which kinds, and what comes of it. `text`, `eq` and `if` take a value of any kind.
#[rustfmt::skip]
const OPS: [(&str, &[Kind], Kind); 18] = [
    ("upper", ONE, Kind::Text), ("lower", ONE, Kind::Text), ("trim", ONE, Kind::Text), ("length", ONE, Kind::Number),
    ("number", ONE, Kind::Number), ("contains", TEXTS, Kind::Flag), ("starts", TEXTS, Kind::Flag), ("concat", TEXTS, Kind::Text),
    ("add", NUMBERS, Kind::Number), ("sub", NUMBERS, Kind::Number), ("mul", NUMBERS, Kind::Number), ("div", NUMBERS, Kind::Number),
    ("mod", NUMBERS, Kind::Number), ("gt", NUMBERS, Kind::Flag), ("lt", NUMBERS, Kind::Flag), ("and", FLAGS, Kind::Flag),
    ("or", FLAGS, Kind::Flag), ("not", &[Kind::Flag], Kind::Flag),
];

/// A program that was checked, and the kind of value it leaves.
#[derive(Clone, Debug, PartialEq)]
pub struct Program {
    steps: Vec<Step>,
    pub gives: Kind,
}

impl Program {
    /// `code` as a program that reads values of the names and kinds `of` says; none for one that could go wrong anywhere.
    pub fn read(code: &Json, of: impl Fn(&str) -> Option<Kind>) -> Option<Self> {
        let code = code.list().filter(|code| matches!(code.len(), 1..=STEPS))?;
        let mut stack = Vec::new();
        let steps = code.iter().map(|token| step(token, &mut stack, &of)).collect::<Option<_>>()?;
        if let [gives] = stack[..] { Some(Self { steps, gives }) } else { None }
    }
    /// The names of the values it reads.
    pub fn reads(&self) -> impl Iterator<Item = &str> {
        self.steps.iter().filter_map(|step| if let Step::Read(name) = step { Some(name.as_str()) } else { None })
    }

    /// What it leaves, of the values that `of` gives. None where one it reads is not there, or of another kind.
    pub fn run(&self, of: impl Fn(&str) -> Option<Value>) -> Option<Value> {
        let mut stack = Vec::new();
        for step in &self.steps {
            let value = match step {
                Step::Put(it) => it.clone(),
                Step::Read(name) => of(name)?,
                Step::Do(op) => done(op, &mut stack)?,
            };
            stack.push(value.held());
        }
        stack.pop()
    }
}

/// One step, and what it does to the kinds of what is on the stack.
fn step(token: &Json, stack: &mut Vec<Kind>, of: &impl Fn(&str) -> Option<Kind>) -> Option<Step> {
    let Some(token) = token.list() else {
        let value = Value::read(token)?;
        stack.push(value.kind());
        return Some(Step::Put(value));
    };
    let name = token.first()?.str()?;
    if let ("read", [_, of_what]) = (name, token) {
        let of_what = of_what.str()?;
        stack.push(of(of_what)?);
        return Some(Step::Read(of_what.into()));
    }
    if token.len() != 1 {
        return None;
    }
    let (op, gives) = match name {
        "text" => stack.pop().map(|_| ("text", Kind::Text))?,
        "eq" => (stack.pop()? == stack.pop()?).then_some(("eq", Kind::Flag))?,
        "if" => {
            let (no, yes, flag) = (stack.pop()?, stack.pop()?, stack.pop()?);
            (no == yes && flag == Kind::Flag).then_some(("if", yes))?
        }
        _ => {
            let (name, takes, gives) = OPS.iter().find(|op| op.0 == name)?;
            let left = stack.len().checked_sub(takes.len()).filter(|left| stack[*left..] == **takes)?;
            stack.truncate(left);
            (*name, *gives)
        }
    };
    stack.push(gives);
    Some(Step::Do(op))
}

/// What an operation makes of what is on the stack. A number that is none counts as 0, and so does what is divided by it.
fn done(op: &str, stack: &mut Vec<Value>) -> Option<Value> {
    use Value::{Flag, Number, Text};
    let last = stack.pop()?;
    let one = |all: std::char::ToUppercase, c: char| if all.len() == 1 { all.last().unwrap_or(c) } else { c };
    Some(match (op, last) {
        ("text", it) => Text(it.said()),
        ("eq", it) => Flag(stack.pop()? == it),
        ("if", no) => {
            let yes = stack.pop()?;
            if stack.pop()? == Flag(true) { yes } else { no }
        }
        ("not", Flag(it)) => Flag(!it),
        (name, Text(b)) => match name {
            "upper" => Text(b.chars().map(|c| one(c.to_uppercase(), c)).collect()),
            "lower" => Text(b.chars().map(|c| c.to_lowercase().next().unwrap_or(c)).collect()),
            "trim" => Text(units::trim(&b).into()),
            "length" => Number(b.chars().count() as i64),
            "number" => Number(units::trim(&b).parse().unwrap_or(0)),
            _ => match (name, stack.pop()?) {
                ("contains", Text(a)) => Flag(a.contains(&b)),
                ("starts", Text(a)) => Flag(a.starts_with(&b)),
                ("concat", Text(a)) => Text(a + &b),
                _ => return None,
            },
        },
        (name, Flag(b)) => match (name, stack.pop()?) {
            ("and", Flag(a)) => Flag(a && b),
            ("or", Flag(a)) => Flag(a || b),
            _ => return None,
        },
        (name, Number(b)) => match (name, stack.pop()?) {
            ("add", Number(a)) => Number(a + b),
            ("sub", Number(a)) => Number(a - b),
            ("mul", Number(a)) => Number(a * b),
            ("div", Number(a)) => Number(a.checked_div(b).unwrap_or(0)),
            ("mod", Number(a)) => Number(a.checked_rem_euclid(b).unwrap_or(0)),
            ("gt", Number(a)) => Flag(a > b),
            ("lt", Number(a)) => Flag(a < b),
            _ => return None,
        },
    })
}
