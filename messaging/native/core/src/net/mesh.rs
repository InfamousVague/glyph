//! The HTTP/1 response stream on the dedicated relay probe socket. Parsing
//! consumes only the current answer. A following reply can already be buffered.
use crate::text::units::{integer, trim};
use crate::time::SECOND;
use crate::{calls, names, wire};

const MOST: usize = 1 << 20;

names! {
    pub enum MeshPart { Status, Header, Size, Chunk, Separator, Trailer, Body, UntilClose, Done }
}
wire! {
    pub struct MeshLimits {
        pub most: u32,
        pub connect: i64,
        pub all: i64,
        pub idle: i64,
        pub connections: u32,
        pub agent: String,
    }
    pub struct MeshGet {
        pub request: Vec<u8>,
        pub secure: bool,
        pub port: u32,
    }
    pub struct MeshState {
        pub part: MeshPart,
        pub status: Option<i64>,
        pub length: Option<i64>,
        pub chunked: bool,
        pub close: bool,
        pub total: u32,
    }
    pub struct MeshRead {
        pub next: MeshState,
        pub used: u32,
        pub body: Vec<u8>,
    }
}

calls! {
    now {
        pub fn mesh_limits() -> MeshLimits {
            MeshLimits {
                most: MOST as u32, connect: 5 * SECOND, all: 7 * SECOND,
                idle: 10 * SECOND, connections: 1, agent: "Uplink".into(),
            }
        }
        pub fn mesh_get(scheme: &str, host: &str, port: Option<u32>, path: &str, query: Option<&str>) -> MeshGet {
            let path = if path.is_empty() { "/" } else { path };
            let query = query.map(|s| format!("?{s}")).unwrap_or_default();
            let suffix = port.map(|p| format!(":{p}")).unwrap_or_default();
            let secure = scheme == "https";
            let request = format!("GET {path}{query} HTTP/1.1\r\nHost: {host}{suffix}\r\nUser-Agent: {}\r\nAccept: application/json\r\n\r\n", mesh_limits().agent);
            MeshGet { request: request.into_bytes(), secure, port: port.unwrap_or(if secure { 443 } else { 80 }) }
        }
        /// A missing result is malformed. An incomplete result can be continued with
        /// the unread suffix and the next bytes from the same socket.
        pub fn mesh_read(state: Option<MeshState>, bytes: &[u8], ended: bool) -> Option<MeshRead> {
            read(state, bytes, ended)
        }
    }
}

fn line(input: &mut &[u8]) -> Option<String> {
    let end = input.windows(2).position(|w| w == b"\r\n")?;
    let text = input[..end].iter().copied().map(char::from).collect();
    *input = &input[end + 2..];
    Some(text)
}

fn read(state: Option<MeshState>, bytes: &[u8], ended: bool) -> Option<MeshRead> {
    use MeshPart::*;
    let mut next = state.unwrap_or(MeshState { part: Status, status: None, length: None, chunked: false, close: false, total: 0 });
    let mut rest = bytes;
    let mut body = vec![];
    loop {
        match next.part {
            Done => break,
            UntilClose => {
                next.total = add(next.total, rest.len())?;
                body.extend_from_slice(rest);
                rest = &[];
                if ended {
                    next.part = Done;
                }
                break;
            }
            Body | Chunk => {
                let need = usize::try_from(next.length?).ok()?;
                add(next.total, need)?;
                let n = rest.len().min(need);
                next.total += n as u32;
                body.extend_from_slice(&rest[..n]);
                rest = &rest[n..];
                next.length = Some((need - n) as i64);
                if n < need {
                    break;
                }
                next.part = if next.part == Body { Done } else { Separator };
            }
            part => {
                let Some(text) = line(&mut rest) else { break };
                match part {
                    Status => {
                        let mut words = text.split(' ');
                        if !words.next()?.starts_with("HTTP/1.") {
                            return None;
                        }
                        next.status = Some(integer(words.next()?)?);
                        next.part = Header;
                    }
                    Header if text.is_empty() => {
                        let status = next.status?;
                        next.part = if matches!(status, 204 | 304) || status / 100 == 1 {
                            Done
                        } else if next.chunked {
                            Size
                        } else if next.length.is_some() {
                            Body
                        } else {
                            next.close = true;
                            UntilClose
                        };
                    }
                    Header => {
                        let Some((name, value)) = text.split_once(':') else { continue };
                        let value = trim(value).to_ascii_lowercase();
                        match trim(name).to_ascii_lowercase().as_str() {
                            "content-length" => next.length = integer(&value),
                            "transfer-encoding" => next.chunked |= value.contains("chunked"),
                            "connection" => next.close |= value.contains("close"),
                            _ => {}
                        }
                    }
                    Size => {
                        let length = i64::from_str_radix(trim(text.split(';').next()?), 16).ok()?;
                        next.length = Some(length);
                        next.part = if length == 0 { Trailer } else { Chunk };
                    }
                    Separator => next.part = Size,
                    Trailer if text.is_empty() => next.part = Done,
                    Trailer => {}
                    _ => unreachable!(),
                }
            }
        }
    }
    if ended && next.part != Done {
        return None;
    }
    Some(MeshRead { next, used: (bytes.len() - rest.len()) as u32, body })
}

fn add(total: u32, count: usize) -> Option<u32> {
    let size = (total as usize).checked_add(count)?;
    (size <= MOST).then_some(size as u32)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};

    fn response(answer: &[u8], fragment: usize) -> Option<Value> {
        let mut start = 0;
        let mut body = vec![];
        let mut state = None;
        loop {
            let end = (start + fragment).min(answer.len());
            let read = mesh_read(state, &answer[start..end], end == answer.len())?;
            start += read.used as usize;
            body.extend(read.body);
            if read.next.part == MeshPart::Done {
                return Some(json!([read.next.status, String::from_utf8_lossy(&body), answer.len() - start, read.next.close]));
            }
            if read.used == 0 {
                return None;
            }
            state = Some(read.next);
        }
    }

    #[test]
    fn old_requests_and_answers_survive_fragmentation_and_keep_the_next_reply() {
        let rows: Value = serde_json::from_str(include_str!("../../vectors/net_http_wire_v1.json")).unwrap();
        let ask = mesh_get("https", "relay.example", Some(8443), "/mesh", Some("c=2"));
        for row in rows.as_array().unwrap() {
            let wire = row[0].as_str().unwrap().as_bytes();
            assert_eq!(ask.request, row[2].as_str().unwrap().as_bytes());
            for split in [37, wire.len()] {
                assert_eq!(response(wire, split).unwrap_or_default(), row[1]);
            }
        }
        let read = mesh_read(None, b"HTTP/1.1 200\r", false).unwrap();
        assert_eq!((read.used, read.next.status), (0, None));
        let read = mesh_read(None, b"HTTP/1.1 200\r\nContent-Length: 3\r\n\r\na", false).unwrap();
        assert_eq!(read.body, b"a");
        assert_eq!(read.next.status, Some(200));
        let last = mesh_read(Some(read.next), b"bcnext", false).unwrap();
        assert_eq!(last.used, 2);
        assert_eq!(last.body, b"bc");
    }
}
