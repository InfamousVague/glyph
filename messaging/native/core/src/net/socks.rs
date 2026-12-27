//! SOCKS5 on the app's loopback connection. Each step consumes exactly one
//! field so a TLS or application byte arriving with the reply stays on the socket.
use crate::{calls, names, wire};
use std::net::{Ipv4Addr, Ipv6Addr};

names! {
    pub enum ProxyField {
        Choice, Accepted, Reply, BoundLength, Bound,
        Greeting, Methods, Identity, Username, PasswordLength, Password,
        Command, HostLength, Hostname, Ipv4, Ipv6, Port, Done,
    }
    pub enum ProxyFailure {
        Hostname, NotProxy, User, Method, Refused, Bound,
        NotSocks, NoMethod, ConnectOnly, Address, Incomplete,
    }
}

wire! {
    pub struct ProxyStep {
        pub field: ProxyField,
        pub take: u32,
        pub send: Vec<u8>,
        pub failure: Option<ProxyFailure>,
        pub code: u8,
        pub host: String,
        pub port: u16,
        pub user: Option<String>,
    }
}

impl ProxyStep {
    fn read(mut self, field: ProxyField, take: u32, send: Vec<u8>) -> Self {
        self.field = field;
        self.take = take;
        self.send = send;
        self
    }

    fn fail(self, failure: ProxyFailure, code: u8, send: Vec<u8>) -> Self {
        Self { failure: Some(failure), code, ..self.read(ProxyField::Done, 0, send) }
    }

    fn connect(self) -> Self {
        let mut ask = vec![5, 1, 0, 3, self.host.len() as u8];
        ask.extend(self.host.as_bytes());
        ask.extend(self.port.to_be_bytes());
        self.read(ProxyField::Reply, 4, ask)
    }
}

calls! {
    now {
        pub fn proxy_client(host: &str, port: u16, isolation: Option<&str>) -> ProxyStep {
            let user = isolation.map(|s| String::from_utf16_lossy(&s.encode_utf16().take(200).collect::<Vec<_>>()));
            let step = ProxyStep {
                field: ProxyField::Choice, take: 2, send: vec![5, 1, if user.is_some() { 2 } else { 0 }],
                failure: None, code: 0, host: host.into(), port, user,
            };
            if host.is_empty() || host.len() > 255 {
                step.fail(ProxyFailure::Hostname, 0, vec![])
            } else { step }
        }
        pub fn proxy_server() -> ProxyStep {
            ProxyStep {
                field: ProxyField::Greeting, take: 2, send: vec![], failure: None, code: 0,
                host: String::new(), port: 0, user: None,
            }
        }
        pub fn proxy_reply(code: u8) -> Vec<u8> {
            vec![5, code, 0, 1, 0, 0, 0, 0, 0, 0]
        }
        pub fn proxy_next(step: ProxyStep, bytes: &[u8]) -> ProxyStep {
            use ProxyFailure as Fail;
            use ProxyField::*;
            if bytes.len() != step.take as usize {
                return step.fail(Fail::Incomplete, 0, vec![]);
            }
            match (step.field, bytes) {
                (Choice, [5, 0]) | (Accepted, [_, 0]) => step.connect(),
                (Choice, [5, 2]) if step.user.is_some() => {
                    let user = step.user.as_deref().unwrap_or_default();
                    let mut send = vec![1, user.len() as u8];
                    send.extend(user.as_bytes());
                    send.extend([1, b'-']);
                    step.read(Accepted, 2, send)
                }
                (Choice, [5, _]) => step.fail(Fail::Method, 0, vec![]),
                (Accepted, _) => step.fail(Fail::User, 0, vec![]),
                (Reply, [5, 0, _, 1]) => step.read(Bound, 6, vec![]),
                (Reply, [5, 0, _, 4]) => step.read(Bound, 18, vec![]),
                (Reply, [5, 0, _, 3]) => step.read(BoundLength, 1, vec![]),
                (Reply, [5, 0, _, _]) => step.fail(Fail::Bound, 0, vec![]),
                (Reply, [5, code, _, _]) => step.fail(Fail::Refused, *code, vec![]),
                (Choice | Reply, _) => step.fail(Fail::NotProxy, 0, vec![]),
                (BoundLength, [n]) => step.read(Bound, u32::from(*n) + 2, vec![]),
                (Bound, _) => step.read(Done, 0, vec![]),
                (Greeting, [5, n]) => step.read(Methods, u32::from(*n), vec![]),
                (Methods, _) if bytes.contains(&2) => step.read(Identity, 2, vec![5, 2]),
                (Methods, _) if bytes.contains(&0) => step.read(Command, 4, vec![5, 0]),
                (Methods, _) => step.fail(Fail::NoMethod, 0, vec![5, 255]),
                (Identity, [_, n]) => step.read(Username, u32::from(*n), vec![]),
                (Username, _) => {
                    let user = Some(String::from_utf8_lossy(bytes).into_owned());
                    ProxyStep { user, ..step.read(PasswordLength, 1, vec![]) }
                }
                (PasswordLength, [n]) => step.read(Password, u32::from(*n), vec![]),
                (Password, _) => step.read(Command, 4, vec![1, 0]),
                (Command, [5, 1, _, 1]) => step.read(Ipv4, 4, vec![]),
                (Command, [5, 1, _, 4]) => step.read(Ipv6, 16, vec![]),
                (Command, [5, 1, _, 3]) => step.read(HostLength, 1, vec![]),
                (Command, [5, 1, _, _]) => step.fail(Fail::Address, 8, proxy_reply(8)),
                (Command, [5, _, _, _]) => step.fail(Fail::ConnectOnly, 7, proxy_reply(7)),
                (Greeting | Command, _) => step.fail(Fail::NotSocks, 0, vec![]),
                (HostLength, [n]) => step.read(Hostname, u32::from(*n), vec![]),
                (Ipv4, [a, b, c, d]) => ProxyStep {
                    host: Ipv4Addr::new(*a, *b, *c, *d).to_string(), ..step.read(Port, 2, vec![])
                },
                (Ipv6, _) if bytes.len() == 16 => {
                    let mut ip = [0; 16];
                    ip.copy_from_slice(bytes);
                    ProxyStep { host: Ipv6Addr::from(ip).to_string(), ..step.read(Port, 2, vec![]) }
                }
                (Hostname, _) => ProxyStep {
                    host: String::from_utf8_lossy(bytes).into_owned(), ..step.read(Port, 2, vec![])
                },
                (Port, [a, b]) => ProxyStep { port: u16::from_be_bytes([*a, *b]), ..step.read(Done, 0, vec![]) },
                _ => step.fail(Fail::Incomplete, 0, vec![]),
            }
        }
    }
}

#[test]
fn both_ends_match_the_phone_read_sizes_replies_and_results() {
    use serde_json::{Value, json};
    let cases: Value = serde_json::from_str(include_str!("../../vectors/net_socks_wire_v1.json")).unwrap();
    for row in cases.as_array().unwrap() {
        let server = row[0] == "server";
        let mut plan = if server { proxy_server() } else { proxy_client("a.test", 443, row[2].as_str()) };
        let input: Vec<u8> = serde_json::from_value(row[1].clone()).unwrap();
        let mut at = 0;
        let mut reads = vec![];
        let mut writes = vec![];
        loop {
            if !plan.send.is_empty() {
                writes.push(plan.send.clone());
            }
            if plan.field == ProxyField::Done {
                break;
            }
            let end = at + plan.take as usize;
            reads.push(plan.take);
            plan = proxy_next(plan, &input[at..end]);
            at = end;
        }
        assert_eq!(at, input.len());
        assert_eq!(json!(reads), row[3]);
        assert_eq!(json!(writes), row[4]);
        if plan.failure.is_some() {
            assert_eq!(json!(plan.code), row[5][0]);
        } else if server {
            assert_eq!(json!([plan.host, plan.port, plan.user]), row[5]);
        } else {
            assert!(row[5].is_null());
        }
    }
    assert_eq!(proxy_client("", 443, None).failure, Some(ProxyFailure::Hostname));
    assert_eq!(proxy_client(&"é".repeat(128), 443, None).failure, Some(ProxyFailure::Hostname));
    assert_eq!(proxy_client("x", 443, Some(&"y".repeat(210))).user.unwrap().len(), 200);
}
