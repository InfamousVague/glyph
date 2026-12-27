//! HTTP and GraphQL results. A busy service is asked one more time when the wait is short.
use crate::json::Json;
use crate::text::units;
use crate::time::SECOND;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Trouble {
    SignedOut,
    Hidden,
    ReadOnly,
    Busy,
    Offline,
    Odd,
    Storage,
    Cancelled,
}

impl Trouble {
    pub fn of(value: &str) -> Self {
        match value {
            "signedOut" => Self::SignedOut,
            "hidden" => Self::Hidden,
            "readOnly" => Self::ReadOnly,
            "busy" => Self::Busy,
            "offline" => Self::Offline,
            "storage" => Self::Storage,
            "cancelled" => Self::Cancelled,
            _ => Self::Odd,
        }
    }
    pub fn name(self) -> &'static str {
        match self {
            Self::SignedOut => "signedOut",
            Self::Hidden => "hidden",
            Self::ReadOnly => "readOnly",
            Self::Busy => "busy",
            Self::Offline => "offline",
            Self::Odd => "odd",
            Self::Storage => "storage",
            Self::Cancelled => "cancelled",
        }
    }
}

pub(super) enum Reply {
    Answer(Json),
    Wait(i64),
}

pub(super) fn http(method: &str, status: i64, body: &str, delay: Option<i64>, retried: bool) -> Result<Reply, Trouble> {
    use Trouble::*;
    match status {
        200..=299 if units::trim(body).is_empty() => Ok(Reply::Answer(Json::Null)),
        200..=299 => Json::read(body).map(Reply::Answer).ok_or(Odd),
        401 => Err(SignedOut),
        403 if method != "GET" => Err(ReadOnly),
        400 | 403 | 404 | 410 | 422 => Err(Hidden),
        429 | 503 | 529 => {
            let wait = delay.unwrap_or(SECOND).max(0);
            if retried || wait > 4 * SECOND { Err(Busy) } else { Ok(Reply::Wait(wait)) }
        }
        500.. => Err(Offline),
        _ => Err(Odd),
    }
}

pub(super) fn graph(words: &str, answer: &Json) -> Result<Json, Trouble> {
    if let Some(errors) = answer.get("errors").and_then(Json::list).filter(|e| !e.is_empty()) {
        let mut said = String::new();
        for error in errors {
            let extras = error.get("extensions").unwrap_or(&Json::Null);
            let code = extras.get_str("code").or_else(|| extras.get_str("errorCode"));
            for part in [code, extras.get_str("type"), error.get_str("message")] {
                said.push(' ');
                said.push_str(part.unwrap_or(""));
            }
        }
        said.make_ascii_lowercase();
        return Err(if said.contains("ratelimited") || said.contains("rate limit") {
            Trouble::Busy
        } else if said.contains("authentication") || said.contains("unauthenticated") {
            Trouble::SignedOut
        } else if (said.contains("forbidden") || said.contains("unauthorized")) && units::trim_start(words).starts_with("mutation") {
            Trouble::ReadOnly
        } else {
            Trouble::Hidden
        });
    }
    answer.get("data").filter(|v| v.map().is_some()).cloned().ok_or(Trouble::Odd)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn result(it: Result<Json, Trouble>) -> Json {
        it.unwrap_or_else(|t| {
            let name = match t {
                Trouble::SignedOut => "signedOut",
                Trouble::Hidden => "hidden",
                Trouble::ReadOnly => "readOnly",
                Trouble::Busy => "busy",
                Trouble::Offline => "offline",
                Trouble::Odd => "odd",
                Trouble::Storage | Trouble::Cancelled => panic!("local error in remote reply"),
            };
            Json::from(name)
        })
    }

    #[test]
    fn requests() {
        let cases = Json::read(include_str!("../../vectors/work_reads_v1.json")).unwrap();
        for row in cases.get("http").unwrap().list().unwrap() {
            let r = row.list().unwrap();
            let ask = |again| http(r[0].str().unwrap(), r[1].int().unwrap(), r[2].str().unwrap(), r[3].int(), again);
            let mut answer = ask(false);
            let mut count = 1;
            if let Ok(Reply::Wait(_)) = answer {
                answer = ask(true);
                count += 1;
            }
            assert_eq!(r[5].int(), Some(count));
            assert_eq!(
                result(answer.map(|a| match a {
                    Reply::Answer(value) => value,
                    Reply::Wait(_) => panic!("third attempt"),
                })),
                r[4]
            );
        }
        for row in cases.get("graph").unwrap().list().unwrap() {
            let r = row.list().unwrap();
            assert_eq!(result(graph(r[0].str().unwrap(), &r[1])), r[2]);
        }
    }

    #[test]
    fn patience_includes_the_fourth_second() {
        assert!(matches!(http("GET", 503, "", None, false), Ok(Reply::Wait(1000))));
        assert!(matches!(http("GET", 429, "", Some(4000), false), Ok(Reply::Wait(4000))));
        assert!(matches!(http("GET", 429, "", Some(4001), false), Err(Trouble::Busy)));
    }
}
