//! Everything a face can ask of the core. A call is a Rust function written once, with its doc, inside `calls!` in
//! the part it belongs to; `bindings` writes the function a face calls. A call's number is its place in [`all`], and
//! both sides carry the same [`contract`], so no face can ask a core of another build for the wrong thing.
use crate::running;
use crate::wire::{Book, In, Out, Put, Shape, Shaped};
use std::cell::Cell;
use std::io::ErrorKind;
use std::panic::{AssertUnwindSafe, catch_unwind, panic_any, resume_unwind};
use std::sync::{LazyLock, Once};

/// One call: how to run it on a request, and what it looks like from outside.
pub struct Call {
    pub name: &'static str,
    pub doc: &'static str,
    pub way: Way,
    /// Runs it on a request it can read, and says how it went.
    pub run: fn(&mut In<'_>, &mut Out) -> Outcome,
    pub shape: fn(&mut Book) -> Said,
}

/// How a call is answered.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Way {
    /// At once, on the thread that asked, a screen's as likely as not: short work on what is given, nothing kept, so
    /// that a browser can hold a second copy of the core for it.
    Now,
    /// On one of the core's own threads, and so it may take its time, touch files and keep things.
    Aside,
    /// By a core that is running, one turn after another (running.rs).
    Turn,
    /// By a core that is running, now and whenever the answer is another.
    Watch,
    /// By a core that is running, with everything now and with what changed after each turn that changed any.
    Feed,
}

impl Way {
    /// Whether it is asked of a core that is running, which does one thing after another.
    pub fn runs(self) -> bool {
        matches!(self, Self::Turn | Self::Watch | Self::Feed)
    }
}

/// The name and shape of each thing given.
pub type Given = Vec<(&'static str, Shape)>;
/// That, and the shape of the answer.
pub type Said = (Given, Shape);

/// How a request went: the first four bytes of every answer.
#[derive(Clone, Copy, PartialEq, Debug)]
#[repr(u32)]
pub enum Outcome {
    /// The answer follows.
    Done,
    /// The world outside refused (a file, a disk): why follows, in words with nothing private in them.
    Refused,
    /// No call has that number, or the request can't be read: a face of another build.
    Unread,
    /// The core failed over it: where in its source follows, and never what was asked.
    Failed,
}

/// Why something outside the core could not be done, in words that name no file and nobody.
#[derive(Debug, PartialEq)]
pub struct Refusal(pub String);

impl Refusal {
    const FULL: &str = "there is no room left on the disk";

    pub fn full() -> Self {
        Self(Self::FULL.into())
    }
    pub fn is_full(&self) -> bool {
        self.0 == Self::FULL
    }
    /// Ends what is being done, however deep in it: with this as the answer where that was begun by [`Refusal::of`], and
    /// else the turn fails, and nothing of it is kept.
    #[track_caller]
    pub fn stop(self) -> ! {
        panic_any(self)
    }
    /// Does something that may be stopped so.
    pub fn of<T>(what: impl FnOnce() -> Result<T, Self>) -> Result<T, Self> {
        catch_unwind(AssertUnwindSafe(what)).unwrap_or_else(|fault| Err(*fault.downcast().unwrap_or_else(|fault| resume_unwind(fault))))
    }
}

impl From<std::io::Error> for Refusal {
    fn from(error: std::io::Error) -> Self {
        if error.kind() == ErrorKind::StorageFull {
            return Self::full();
        }
        // An error of the system's says what, never which file. One made in this crate says only what it is given.
        Self(error.to_string())
    }
}

/// What a call gives back: something of the wire, or that or a [`Refusal`].
pub trait Answer {
    type Of: Put;
    fn write(self, out: &mut Out) -> Outcome;
}

impl<T: Put> Answer for T {
    type Of = T;
    fn write(self, out: &mut Out) -> Outcome {
        self.put(out);
        Outcome::Done
    }
}

impl<T: Put> Answer for Result<T, Refusal> {
    type Of = T;
    fn write(self, out: &mut Out) -> Outcome {
        match self {
            Ok(it) => it.write(out),
            Err(why) => {
                why.0.put(out);
                Outcome::Refused
            }
        }
    }
}

/// The calls of one part of the core, each group answered in a [`Way`] of its own. Those in `turn`, `watch` and `feed` are
/// given the core they are asked of before anything else, and those in `feed` then whether this is the first time, when they
/// say everything. After that they say what the last turn changed, or none.
#[macro_export]
macro_rules! calls {
    ($(now { $($now:tt)* })? $(aside { $($aside:tt)* })? $(turn { $($turn:tt)* })? $(watch { $($watch:tt)* })? $(feed { $($feed:tt)* })?) => {
        $($($now)*)?
        $($($aside)*)?
        $($($turn)*)?
        $($($watch)*)?
        $($($feed)*)?
        pub static CALLS: &[&[$crate::calls::Call]] = &[
            $($crate::calls!(@plain Now $($now)*),)?
            $($crate::calls!(@plain Aside $($aside)*),)?
            $($crate::calls!(@turn $($turn)*),)?
            $($crate::calls!(@watch $($watch)*),)?
            $($crate::calls!(@feed $($feed)*),)?
        ];
    };
    (@plain $way:ident $( $(#[doc = $doc:literal])* pub fn $name:ident($($arg:ident: $t:ty),* $(,)?) $(-> $r:ty)? $body:block )*) => {
        &[$( $crate::calls!(@call $way [$($doc)*] $name [$($arg: $t),*] [$($r)?] |from, out| {
            $crate::calls!(@take from $($arg: $t),*);
            $crate::calls::Answer::write($name($($arg),*), out)
        }) ),*]
    };
    (@turn $( $(#[doc = $doc:literal])* pub fn $name:ident($core:ident: &mut Core $(, $arg:ident: $t:ty)* $(,)?) $(-> $r:ty)? $body:block )*) => {
        &[$( $crate::calls!(@call Turn [$($doc)*] $name [$($arg: $t),*] [$($r)?] |from, out| $crate::running::turn(from, out, |$core, from, out| {
            $crate::calls!(@take from $($arg: $t),*);
            $crate::calls::Answer::write($name($core $(, $arg)*), out)
        })) ),*]
    };
    (@watch $( $(#[doc = $doc:literal])* pub fn $name:ident($core:ident: &Core $(, $arg:ident: $t:ty)* $(,)?) -> $r:ty $body:block )*) => {
        &[$( $crate::calls!(@call Watch [$($doc)*] $name [$($arg: $t),*] [$r] |from, out| $crate::running::watch(from, out, false, |$core, _, from, out| {
            $crate::calls!(@take from $($arg: $t),*);
            $crate::calls::Answer::write($name($core $(, $arg)*), out)
        })) ),*]
    };
    (@feed $( $(#[doc = $doc:literal])* pub fn $name:ident($core:ident: &Core, $first:ident: bool $(, $arg:ident: $t:ty)* $(,)?) -> Option<$r:ty> $body:block )*) => {
        &[$( $crate::calls!(@call Feed [$($doc)*] $name [$($arg: $t),*] [$r] |from, out| $crate::running::watch(from, out, true, |$core, $first, from, out| {
            $crate::calls!(@take from $($arg: $t),*);
            $name($core, $first $(, $arg)*).map_or($crate::calls::Outcome::Done, |said| $crate::calls::Answer::write(said, out))
        })) ),*]
    };
    (@take $from:ident $($arg:ident: $t:ty),*) => {
        $( let Some($arg) = <$t as $crate::wire::Take>::take($from) else { return $crate::calls::Outcome::Unread }; )*
        if !$from.finished() {
            return $crate::calls::Outcome::Unread;
        }
    };
    (@call $way:ident [$($doc:literal)*] $name:ident [$($arg:ident: $t:ty),*] [$($r:ty)?] $run:expr) => {
        $crate::calls::Call {
            name: stringify!($name),
            doc: concat!($($doc, "\n"),*),
            way: $crate::calls::Way::$way,
            run: $run,
            shape: |book| (
                vec![$( (stringify!($arg), <$t as $crate::wire::Shaped>::shape(book)) ),*],
                $crate::calls!(@shape book $($r)?),
            ),
        }
    };
    (@shape $book:ident) => { <() as $crate::wire::Shaped>::shape($book) };
    (@shape $book:ident $r:ty) => { <<$r as $crate::calls::Answer>::Of as $crate::wire::Shaped>::shape($book) };
}

/// Every call there is, in the order of the parts in lib.rs.
pub fn all() -> impl Iterator<Item = &'static Call> {
    crate::PARTS.iter().flat_map(|part| part.iter()).flat_map(|some| some.iter())
}

/// The bytes an answer begins with: its outcome, then the ticket of one that was put aside (door.rs).
pub const HEAD: usize = 8;

thread_local! {
    /// Where the last failure on this thread was, in the core's source.
    static FAILED_AT: Cell<Option<String>> = const { Cell::new(None) };
}

/// Runs one request and writes its answer.
pub fn answer(number: u32, request: &[u8]) -> Vec<u8> {
    static QUIET: Once = Once::new();
    // The usual message of a failure can quote what was being worked on, and goes to a log. Only the place is kept.
    QUIET.call_once(|| {
        let usual = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            // The same words for it from a core built on Windows.
            FAILED_AT.set(info.location().map(|at| format!("{}:{}", at.file().replace('\\', "/"), at.line())));
            if cfg!(test) {
                usual(info);
            }
        }))
    });
    let mut out = Out(vec![0; HEAD]);
    // A failure in one call is that call's and not the app's end. What a part keeps between calls it holds behind a
    // lock, and a lock whose holder failed fails the next call too, rather than go on from half a change.
    let went = catch_unwind(AssertUnwindSafe(|| match all().nth(number as usize) {
        Some(call) => (call.run)(&mut In::new(request), &mut out),
        None => Outcome::Unread,
    }));
    let went = went.unwrap_or_else(|_| {
        out.0.truncate(HEAD);
        FAILED_AT.take().unwrap_or_default().put(&mut out);
        Outcome::Failed
    });
    out.0[..4].copy_from_slice(&(went as u32).to_le_bytes());
    out.0
}

/// A number for the whole table: every name, every thing given and every type.
pub fn contract() -> u32 {
    static SAID: LazyLock<u32> = LazyLock::new(|| {
        let mut book = Book::new();
        let mut said = String::new();
        for call in all() {
            said += &format!("{} {:?} {:?}\n", call.name, call.way, (call.shape)(&mut book));
        }
        for question in running::questions() {
            said += &format!("{} {:?}\n", question.name, (question.shape)(&mut book));
        }
        running::Parcel::shape(&mut book);
        for (name, record) in &book {
            let fields: Vec<_> = record.fields.iter().map(|(name, shape, _)| (name, shape)).collect();
            said += &format!("{name} {fields:?}\n");
        }
        // FNV-1a: it has to tell two builds apart, not to stop anyone.
        said.bytes().fold(0x811c_9dc5, |hash, byte| (hash ^ u32::from(byte)).wrapping_mul(0x0100_0193))
    });
    *SAID
}

#[cfg(test)]
mod tests {
    use super::*;

    calls! {
        now {
            /// Adds.
            pub fn sum(numbers: Vec<i64>, more: i64) -> i64 {
                numbers.iter().sum::<i64>() + more
            }
            pub fn nothing() {}
        }
        aside {
            pub fn shout(text: &str) -> Option<String> {
                (!text.is_empty()).then(|| text.to_uppercase())
            }
            pub fn read_it(path: &str) -> Result<Vec<u8>, Refusal> {
                Ok(std::fs::read(path)?)
            }
        }
    }

    fn run(call: &Call, request: &[u8]) -> (Outcome, Vec<u8>) {
        let mut out = Out::default();
        ((call.run)(&mut In::new(request), &mut out), out.0)
    }

    #[test]
    fn a_call_is_run_from_its_bytes() {
        let [now, aside] = CALLS else { panic!() };
        let mut request = Out::default();
        vec![1i64, 2, 3].put(&mut request);
        4i64.put(&mut request);
        assert_eq!(run(&now[0], &request.0), (Outcome::Done, 10i64.to_le_bytes().to_vec()));
        // One byte too many, or too few, and it is not run at all.
        request.0.push(0);
        assert_eq!(run(&now[0], &request.0).0, Outcome::Unread);
        request.0.truncate(9);
        assert_eq!(run(&now[0], &request.0).0, Outcome::Unread);
        assert_eq!((now[0].doc, now[1].doc, now[0].way, aside[0].way), (" Adds.\n", "", Way::Now, Way::Aside));
        nothing();
        assert_eq!(shout(""), None);
    }

    #[test]
    fn a_file_that_is_not_there_is_refused_and_not_named() {
        let mut request = Out::default();
        "/nowhere/secret-name".put(&mut request);
        let (went, said) = run(&CALLS[1][1], &request.0);
        assert_eq!(went, Outcome::Refused);
        assert!(!String::from_utf8_lossy(&said).contains("secret-name"));
    }

    #[test]
    fn a_number_nobody_has_and_a_request_nobody_can_read() {
        let unread = (Outcome::Unread as u32).to_le_bytes();
        assert_eq!(answer(u32::MAX, &[])[..4], unread);
        let first = all().position(|call| !(call.shape)(&mut Book::new()).0.is_empty()).unwrap();
        assert_eq!(answer(first as u32, &[])[..4], unread);
    }

    #[test]
    fn no_two_calls_share_a_name() {
        let mut names: Vec<_> = all().map(|call| call.name).collect();
        let n = names.len();
        names.sort_unstable();
        names.dedup();
        assert_eq!(names.len(), n);
    }
}
