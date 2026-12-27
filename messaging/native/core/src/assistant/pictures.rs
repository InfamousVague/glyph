//! A picture that a plugin's service draws: what is said to the service over MCP, and what of its answers is believed.
//! Nothing of any chat goes with what is asked for, and no picture is ever asked for a second time by itself: each one
//! costs the person money.
//!
//! The host sends and fetches. It puts the person's token in the header of what goes to the service, and in nothing else:
//! a picture is fetched without it.
use super::talk::Lines;
use super::turns::is_type;
use crate::crypto::{random, sha256};
use crate::files::hex;
use crate::json;
use crate::json::{Json, Map};
use crate::names;
use crate::relays::address::{form, read_query};
use crate::text::{base64, units};

/// How long to wait before a picture that is being drawn is asked after again, and how often it is.
const PAUSE: i64 = 3000;
const LOOKS: u32 = 60;
/// The largest answer, and the largest picture.
pub const MOST: usize = 16 << 20;
const LONGEST: usize = 1500;
const PAGES: u32 = 8;
const PROTOCOLS: [&str; 3] = ["2025-11-25", "2025-06-18", "2025-03-26"];
/// Where a sign-in comes back to on this computer.
pub(super) const HERE: &str = "127.0.0.1:53943";

names! {
    pub enum PictureKind { Reaction, Image, Sticker }
}

names! {
    /// Why there is no picture. The app has words for each.
    pub enum PictureProblem { Auth, Access, Limit, Missing, Invalid, Refused, Timeout, Network }
}
use PictureProblem::{Access, Auth, Invalid, Limit, Missing, Network, Refused, Timeout};

impl PictureKind {
    /// What the service is told of it, before the person's own words.
    pub(super) fn direction(self) -> &'static str {
        match self {
            Self::Reaction => "One expressive reaction icon, bold silhouette, readable at 48 pixels. Center on a transparent square, no lettering.",
            Self::Image => "One finished standalone image, without a mockup or frame.",
            Self::Sticker => {
                "One centered die-cut sticker with a continuous white outline and generous margins on a square canvas. \
                 Return a transparent PNG with real alpha outside the outline. Never draw a checkerboard, grid or shadow. \
                 If alpha is unavailable, use a completely solid white background."
            }
        }
    }

    /// The longest side it is kept with.
    pub fn side(self) -> u32 {
        [192, 2048, 512][self as usize]
    }
}

crate::wire! {
    /// What a checked plugin says of its service.
    pub struct PictureService {
        pub name: String,
        pub developer: Option<String>,
        pub title: String,
        pub endpoint: String,
        /// Where its pictures may be fetched from: this place, and those under it.
        pub domain: String,
        pub issuer: String,
        pub codex_client: String,
        pub client_id: String,
        pub tool: String,
        pub status_tools: Vec<String>,
    }
}
pub use PictureService as Service;

impl Service {
    /// The name a sign-in is kept under. A plugin that comes to speak to another service has another, and gets no token
    /// that was meant for the one before.
    pub fn identity(&self) -> String {
        let rest = [&self.title, &self.endpoint, &self.domain, &self.issuer, &self.codex_client, &self.client_id, &self.tool];
        let mut all = vec![Json::from(self.name.as_str()), Json::from(self.developer.as_deref())];
        all.extend(rest.into_iter().map(|it| Json::from(it.as_str())));
        all.push(self.status_tools.clone().into());
        hex(&sha256(Json::from(all).to_string().as_bytes()))
    }

    /// Whether a picture may be fetched from there.
    fn is_ours(&self, url: &str) -> bool {
        read_https(url).is_some_and(|(host, ..)| host == self.domain || host.strip_suffix(&self.domain).is_some_and(|it| it.ends_with('.')))
    }

    /// The name of the service in the settings that Codex is started with for this account.
    pub fn codex_name(&self, owner: &str) -> String {
        let scope = sha256(format!("{}:{}", owner.to_lowercase(), self.identity()).as_bytes());
        format!("uplink_{}_{}", self.name, &hex(&scope)[..20])
    }

    /// What Codex is started with, so that it speaks to this one service and no other. It keeps the sign-in itself.
    pub fn codex_settings(&self, owner: &str) -> [String; 6] {
        self.settings_at(owner, &self.endpoint)
    }

    pub(super) fn settings_at(&self, owner: &str, endpoint: &str) -> [String; 6] {
        let text = |it: &str| Json::from(it).to_string();
        let tools = Json::from([&self.tool].into_iter().chain(&self.status_tools).cloned().collect::<Vec<_>>());
        let service = format!(
            "mcp_servers.{}={{url={}, oauth={{client_id={}}}, enabled_tools={tools}}}",
            self.codex_name(owner),
            text(endpoint),
            text(&self.codex_client)
        );
        ["app-server", "--stdio", "-c", "mcp_oauth_credentials_store=\"keyring\"", "-c", &service].map(Into::into)
    }

    /// Whether the page Codex would have the person sign in on is the service's own, and for the client it was given.
    pub fn may_open(&self, url: &str) -> bool {
        let own = format!("{}/oauth/authorize", self.issuer);
        let Some(((host, path, query), (its_host, its_path, _))) = read_https(url).zip(read_https(&own)) else { return false };
        let client = read_query(query).and_then(|mut it| it.remove("client_id"));
        !self.codex_client.is_empty() && host == its_host && path == its_path && client.as_ref() == Some(&self.codex_client)
    }
}

/// The host in small letters, the path, and what is asked of a plain `https` address. None for one with a name or another
/// port in it, or that two readers could take for two different places.
fn read_https(url: &str) -> Option<(String, &str, &str)> {
    let rest = url.get(8..).filter(|_| url[..8].eq_ignore_ascii_case("https://"))?;
    let (rest, _) = rest.split_once('#').unwrap_or((rest, ""));
    let (rest, query) = rest.split_once('?').unwrap_or((rest, ""));
    let (place, path) = rest.split_at(rest.find('/').unwrap_or(rest.len()));
    let host = place.strip_suffix(":443").unwrap_or(place).to_ascii_lowercase();
    let is_host = !host.is_empty() && host.bytes().all(|c| c.is_ascii_alphanumeric() || b".-".contains(&c));
    (is_host && url.bytes().all(|c| c.is_ascii_graphic() && c != b'\\')).then_some((host, path, query))
}

/// The one name in the device's vault that an account's sign-ins are kept under, all of them, so that signing out finds
/// those of plugins that are gone.
pub fn vault_name(owner: &str) -> String {
    format!("mcp_images_{}", if owner.is_empty() { "local".into() } else { owner.to_lowercase() })
}

/// Whether a text a person gave can be a token at all.
pub fn is_token(text: &str) -> bool {
    !text.is_empty() && !text.contains(crate::text::is_gap)
}

/// What to do next for a picture.
#[derive(Clone, Debug, PartialEq)]
pub enum Next {
    /// Call this method of the service, and tell what it brings ([`Drawing::brought`]).
    Call(&'static str, Json),
    /// Tell the service this, which it doesn't answer.
    Tell(&'static str),
    /// Wait this long, and then ask for what is next once more ([`Drawing::again`]).
    Wait(i64),
    /// Fetch the picture there, without the token and without following it to another place.
    Fetch(String),
    /// It is here.
    Picture(Vec<u8>),
    /// The service can be reached and draws pictures. No more was wanted.
    Ready,
}

type Step = Result<Next, PictureProblem>;

/// One sitting with the service, for one picture at most.
pub struct Drawing {
    service: Service,
    wants: Option<(PictureKind, String)>,
    /// The service's tools that are of use here.
    tools: Map,
    protocol: Option<&'static str>,
    /// The name the service gave this sitting.
    pub session: Option<String>,
    asked: i64,
    pages: u32,
    looks: u32,
    task: Option<String>,
    project: Option<String>,
}

impl Drawing {
    /// One that sees whether the service can be used, and has it draw what is wanted, where something is.
    pub fn new(service: Service, wants: Option<(PictureKind, &str)>) -> Result<Self, PictureProblem> {
        let wants = wants.map(|(kind, words)| (kind, units::trim(words).to_owned()));
        if wants.as_ref().is_some_and(|(_, it)| it.is_empty() || units::length(it) > LONGEST) {
            return Err(Invalid);
        }
        let (tools, session) = (Map::default(), None);
        Ok(Self { service, wants, tools, protocol: None, session, asked: 0, pages: 0, looks: 0, task: None, project: None })
    }

    /// The first thing to do, where the service is spoken to directly.
    pub fn begin(&self) -> Next {
        let us = json!({"name": "Uplink", "version": "1.0.0"});
        Next::Call("initialize", json!({"protocolVersion": PROTOCOLS[0], "clientInfo": us, "capabilities": Map::default()}))
    }
    /// The same where Codex speaks to it, which knows the tools.
    pub fn begin_with(&mut self, tools: &Json) -> Step {
        for (name, tool) in tools.members() {
            self.keep(name, tool);
        }
        self.draw()
    }

    /// The headers and the body of what is sent for a call, but for the token.
    pub fn request(&mut self, method: &str, params: Json, is_told: bool) -> (Vec<(&'static str, String)>, String) {
        self.asked += 1;
        let mut headers = vec![("Accept", "application/json, text/event-stream".into()), ("Content-Type", "application/json".into())];
        headers.extend(self.session.clone().map(|it| ("Mcp-Session-Id", it)));
        headers.extend(self.protocol.map(|it| ("MCP-Protocol-Version", it.into())));
        let mut body = json!({"jsonrpc": "2.0"}).into_map();
        if !is_told {
            body.set("id", self.asked);
        }
        body.set("method", method);
        body.set("params", params);
        (headers, Json::from(body).to_string())
    }
    /// What the answer to the last request is read with.
    pub fn answer(&self, content_type: &str) -> Reply {
        let is_stream = content_type.to_ascii_lowercase().starts_with("text/event-stream");
        Reply { id: self.asked, is_stream, lines: Lines::default(), whole: Vec::new(), event: Vec::new() }
    }

    /// What a call brought, or nothing where the service was only told something.
    pub fn brought(&mut self, result: &Json) -> Step {
        if result.get("isError") == Some(&Json::Bool(true)) {
            return Err(Refused);
        }
        if self.looks > 0 {
            return self.look(result);
        }
        if self.protocol.is_none() {
            let its = result.get_str("protocolVersion");
            self.protocol = Some(PROTOCOLS.into_iter().find(|it| Some(*it) == its).ok_or(Invalid)?);
            return Ok(Next::Tell("notifications/initialized"));
        }
        for tool in result.get("tools").and_then(Json::list).unwrap_or_default() {
            if let Some(name) = tool.get_text("name") {
                self.keep(&name, tool);
            }
        }
        let more = result.get_text("nextCursor").filter(|it| !it.is_empty());
        if self.pages > 0 && more.is_none() || self.pages == PAGES {
            return self.draw();
        }
        self.pages += 1;
        Ok(Next::Call("tools/list", more.map_or_else(|| Map::default().into(), |it| json!({"cursor": it}))))
    }

    fn keep(&mut self, name: &str, tool: &Json) {
        if (name == self.service.tool || self.service.status_tools.iter().any(|it| it == name)) && tool.map().is_some() {
            self.tools.set(name, tool.clone());
        }
    }

    /// What a tool may be called with. It is sent nothing it doesn't know, as a call that fails for it may cost as much as
    /// one that doesn't.
    fn field(&self, tool: &str, name: &str) -> Option<&Json> {
        self.tools.get(tool)?.get("inputSchema")?.get("properties")?.get(name)
    }

    fn call(tool: &str, args: Map) -> Next {
        Next::Call("tools/call", json!({"name": tool, "arguments": args}))
    }

    fn draw(&mut self) -> Step {
        let tool = &self.service.tool;
        if self.tools.get(tool).is_none() {
            return Err(Missing);
        }
        let Some((kind, words)) = &self.wants else { return Ok(Next::Ready) };
        let has = |name| self.field(tool, name).is_some();
        let offers = |name, one: &str| {
            let all = self.field(tool, name).and_then(|it| it.get("enum")?.list());
            all.is_some_and(|all| all.iter().any(|it| it.str() == Some(one)))
        };
        let mut args = json!({"prompt": format!("{}\n{words}", kind.direction())}).into_map();
        if has("include_images") {
            args.set("include_images", true);
        }
        if has("aspect_ratio") && *kind != PictureKind::Image {
            args.set("aspect_ratio", "1:1");
        }
        if *kind == PictureKind::Sticker {
            if offers("background", "transparent") {
                args.set("background", "transparent");
            } else if self.field(tool, "transparent_background").is_some_and(|it| is_type(it, "boolean")) {
                args.set("transparent_background", true);
            }
            if offers("output_format", "png") {
                args.set("output_format", "png");
            }
        }
        let next = Self::call(tool, args);
        self.looks = 1;
        Ok(next)
    }

    /// Finds the picture in what came, or what to ask after to have it.
    fn look(&mut self, result: &Json) -> Step {
        let mut parts = Vec::new();
        gather(result.clone(), 0, &mut parts);
        for part in &parts {
            let status = part.get_text("status").unwrap_or_default().to_lowercase();
            if ["failed", "error", "rejected", "cancelled", "canceled", "blocked"].contains(&&*status) {
                return Err(Refused);
            }
            self.project = self.project.take().or_else(|| part.get_text("project_id"));
            let first = || part.get("task_ids")?.list()?.first()?.str().map(Into::into);
            self.task = self.task.take().or_else(|| part.get_text("task_id")).or_else(first);
        }
        for part in &parts {
            let data = part.get("data").filter(|_| is_type(part, "image")).and_then(Json::str).or(part.get_str("b64_json"));
            if let Some(data) = data {
                if data.len() > MOST {
                    return Err(Invalid);
                }
                return base64::decode(data).filter(|it| !it.is_empty()).map(Next::Picture).ok_or(Invalid);
            }
        }
        let urls =
            parts.iter().filter_map(|it| ["image_url", "artifact_url", "url"].iter().find_map(|key| it.get(key).filter(|it| !it.is_null()))?.str());
        if let Some(url) = urls.into_iter().find(|it| self.service.is_ours(it)) {
            return Ok(Next::Fetch(url.into()));
        }
        if self.task.as_ref().is_none_or(String::is_empty) || self.status_tool().is_none() {
            return Err(Invalid);
        }
        if self.looks > LOOKS {
            return Err(Timeout);
        }
        self.looks += 1;
        Ok(Next::Wait(PAUSE))
    }

    fn status_tool(&self) -> Option<&String> {
        self.service.status_tools.iter().find(|it| self.tools.get(it).is_some())
    }

    /// Asks after the picture that is being drawn.
    pub fn again(&self) -> Step {
        let (tool, task) = self.status_tool().zip(self.task.as_deref()).ok_or(Invalid)?;
        let has = |name| self.field(tool, name).is_some();
        let is_one = has("task_id") && !has("task_ids");
        let mut args = if is_one { json!({"task_id": task}) } else { json!({"task_ids": vec![task]}) }.into_map();
        if let Some(project) = self.project.as_deref().filter(|_| has("project_id")) {
            args.set("project_id", project);
        }
        if has("include_images") {
            args.set("include_images", true);
        }
        Ok(Self::call(tool, args))
    }
}

/// Every map in an answer that may say something of a picture, the inner ones first. Words are only read where they are
/// JSON: no id and no address is ever taken out of prose.
fn gather(it: Json, depth: u32, to: &mut Vec<Json>) {
    if depth > 8 {
        return;
    }
    if let Json::List(all) = it {
        return all.into_iter().for_each(|it| gather(it, depth + 1, to));
    }
    if it.map().is_none() {
        return;
    }
    if let Some(inner) = it.get("text").and_then(Json::str).filter(|_| is_type(&it, "text")).and_then(Json::read) {
        gather(inner, depth + 1, to);
    }
    const PLACES: [&str; 12] =
        ["structuredContent", "content", "tasks", "task", "artifacts", "artifact", "output", "image", "images", "outputs", "result", "data"];
    let mut map = it.into_map();
    for place in PLACES {
        if map.get(place).is_some_and(|it| it.map().is_some() || it.list().is_some()) {
            gather(map.remove(place).unwrap_or(Json::Null), depth + 1, to);
        }
    }
    to.push(map.into());
}

/// What a status of the service means, or one of the place a picture is fetched from.
pub fn refusal(status: u16) -> Option<PictureProblem> {
    match status {
        200..300 => None,
        401 => Some(Auth),
        403 => Some(Access),
        402 | 429 => Some(Limit),
        _ => Some(Network),
    }
}

/// The answer to one request, as it comes in. The service may send news of how it goes before it, and may leave the
/// connection open after it.
pub struct Reply {
    id: i64,
    is_stream: bool,
    lines: Lines,
    whole: Vec<u8>,
    event: Vec<String>,
}

impl Reply {
    /// More of it came. Something where that was all that is waited for.
    pub fn read(&mut self, bytes: &[u8]) -> Option<Result<Json, PictureProblem>> {
        if self.whole.len() + bytes.len() > MOST {
            return Some(Err(Invalid));
        }
        if !self.is_stream {
            self.whole.extend_from_slice(bytes);
            return None;
        }
        let Some(lines) = self.lines.read(bytes) else { return Some(Err(Invalid)) };
        for line in lines {
            if let Some(data) = line.strip_prefix("data:") {
                self.event.push(units::trim_start(data).into());
            }
            if !line.is_empty() || self.event.is_empty() {
                continue;
            }
            match Json::read(&std::mem::take(&mut self.event).join("\n")) {
                None => return Some(Err(Invalid)),
                Some(it) if it.get("id") == Some(&Json::Int(self.id)) => return Some(result(it)),
                Some(_) => {}
            }
        }
        None
    }
    /// Nothing more comes.
    pub fn end(self) -> Result<Json, PictureProblem> {
        let all = std::str::from_utf8(&self.whole).ok().and_then(Json::read);
        result(all.filter(|it| it.get("id") == Some(&Json::Int(self.id))).ok_or(Invalid)?)
    }
}

fn result(answer: Json) -> Result<Json, PictureProblem> {
    let mut answer = answer.into_map();
    let has_failed = answer.get("error").is_some_and(|it| !it.is_null());
    answer.remove("result").filter(|it| it.map().is_some() && !has_failed).ok_or(Invalid)
}

/// A sign-in on the service's own page, in the person's browser, which brings them back to this computer.
pub struct SignIn {
    service: Service,
    verifier: String,
    state: String,
    is_over: bool,
}

impl SignIn {
    /// None where the service knows no such client as Uplink.
    pub fn new(service: Service) -> Option<Self> {
        let random = || base64::for_link(&random::<32>());
        (!service.client_id.is_empty()).then(|| Self { service, verifier: random(), state: random(), is_over: false })
    }

    /// The path that is listened on, at [`HERE`].
    pub fn path(&self) -> String {
        format!("/{}/callback", self.service.name)
    }

    /// The page to open.
    pub fn url(&self) -> String {
        let all = form(&[
            ("client_id", &self.service.client_id),
            ("response_type", "code"),
            ("redirect_uri", &format!("http://{HERE}{}", self.path())),
            ("resource", &self.service.endpoint),
            ("code_challenge_method", "S256"),
            ("code_challenge", &base64::for_link(&sha256(self.verifier.as_bytes()))),
            ("state", &self.state),
        ]);
        format!("{}/oauth/authorize?{all}", self.service.issuer)
    }

    /// Somebody opened the address the person is to come back to. None where it isn't them, and else the code they
    /// bring, which is nothing where they said no. It is taken once.
    pub fn came(&mut self, method: &str, host: &str, target: &str) -> Option<Option<String>> {
        let (path, query) = target.split_once('?')?;
        let mut query = read_query(query).filter(|_| !self.is_over && method == "GET" && host == HERE && path == self.path())?;
        if query.remove("state").as_ref() != Some(&self.state) {
            return None;
        }
        let code = query.remove("code").filter(|it| !it.is_empty());
        if code.is_none() && !query.contains_key("error") {
            return None;
        }
        self.is_over = true;
        Some(code.filter(|_| !query.contains_key("error")))
    }

    /// What is sent, to the address of [`trade_url`], to have a token for the code.
    pub fn trade(&self, code: &str) -> String {
        let back = format!("http://{HERE}{}", self.path());
        let own = [("grant_type", "authorization_code"), ("code_verifier", &self.verifier), ("code", code), ("redirect_uri", &back)];
        form(&[&own[..], &[("client_id", &self.service.client_id), ("resource", &self.service.endpoint)]].concat())
    }
}

/// Where tokens are had from.
pub fn trade_url(service: &Service) -> String {
    format!("{}/oauth/token", service.issuer)
}

/// What is sent there to have a new token for an old one.
pub fn renewal(service: &Service, refresh: &str) -> String {
    let all = [("grant_type", "refresh_token"), ("refresh_token", refresh), ("client_id", &service.client_id), ("resource", &service.endpoint)];
    form(&all)
}

/// A token as it is kept in the vault, out of the service's answer to either. `had` is the one it was asked with, which
/// goes on being good where no new one came.
pub fn grant(answer: &str, had: Option<&str>, now: i64) -> Option<String> {
    let answer = Json::read(answer)?;
    let access = answer.get_text("access_token").filter(|it| !it.is_empty())?;
    let refresh = answer.get_text("refresh_token").or(had.map(Into::into));
    let lasts = answer.get("expires_in").and_then(|it| it.whole().or_else(|| it.str()?.parse().ok()));
    let expires = lasts.map(|it| now.saturating_add(it.saturating_mul(1000)));
    Some(json!({"access": access, "refresh": refresh, "expires": expires}).to_string())
}

/// Whether a kept token is at its end, or so near it that it might be on the way.
pub fn is_stale(kept: &str, now: i64) -> bool {
    Json::read(kept).and_then(|it| it.get("expires")?.whole()).is_some_and(|it| it <= now.saturating_add(30_000))
}

#[cfg(test)]
mod tests {
    use super::super::tests::{Dice, recorded};
    use super::*;
    use crate::crypto::tests::fix;

    fn service(from: &Json) -> Service {
        let at = |place| from.word_at(place).to_owned();
        Service {
            name: at(0),
            developer: from.nth(1).str().map(Into::into),
            title: at(2),
            endpoint: at(3),
            domain: at(4),
            issuer: at(5),
            codex_client: at(6),
            client_id: at(7),
            tool: at(8),
            status_tools: from.nth(9).rows().iter().map(|it| it.str().unwrap().into()).collect(),
        }
    }
    fn artroom() -> Service {
        service(recorded("services").nth(0))
    }
    fn tool(fields: &[&str]) -> Json {
        json!({"inputSchema": json!({"properties": Map(fields.iter().map(|it| ((*it).into(), Json::Null)).collect())})})
    }

    #[test]
    fn a_service_goes_by_the_name_it_had() {
        for row in recorded("services").rows() {
            assert_eq!(service(row).identity(), row.word_at(10));
        }
        for row in recorded("vault names").rows() {
            assert_eq!(vault_name(row.word_at(0)), row.word_at(1));
        }
        for (kind, row) in PictureKind::ALL.iter().zip(recorded("directions").rows()) {
            assert_eq!((kind.direction(), Some(i64::from(kind.side()))), (row.word_at(0), row.nth(1).int()));
        }
    }

    /// Asks for a picture as the Dart did, with the answers it had, and compares what is sent and how it ends.
    #[test]
    fn a_picture_is_asked_for_as_it_was() {
        for row in recorded("drawings").rows() {
            let end =
                draw(row).err().map_or("here", |it| ["auth", "access", "limit", "missing", "invalid", "refused", "timeout", "network"][it as usize]);
            assert_eq!(end, row.word_at(4), "{row}");
        }
    }

    fn draw(row: &Json) -> Result<(), PictureProblem> {
        let kind = PictureKind::ALL[["reaction", "image", "sticker"].iter().position(|it| *it == row.word_at(0)).unwrap()];
        let mut it = Drawing::new(artroom(), Some((kind, row.word_at(1))))?;
        let mut log = row.nth(3).rows().iter();
        let mut next = if row.nth(2).is_null() { it.begin() } else { it.begin_with(row.nth(2))? };
        loop {
            let (method, params, is_told) = match next {
                Next::Call(method, params) => (method, params, false),
                Next::Tell(method) => (method, Map::default().into(), true),
                Next::Wait(time) => {
                    assert_eq!(time, PAUSE);
                    next = it.again()?;
                    continue;
                }
                Next::Fetch(url) => {
                    let row = log.next().unwrap();
                    // What Dart sends has no port that goes without saying, and its host in small letters.
                    assert_eq!(url.replace("EXAMPLE.org:443", "example.org"), row.word_at(1));
                    return refusal(u16::try_from(row.nth(2).int().unwrap()).unwrap()).map_or(Ok(()), Err);
                }
                Next::Picture(bytes) => {
                    assert!(bytes.starts_with(b"\x89PNG") && log.next().is_none());
                    return Ok(());
                }
                Next::Ready => panic!("a picture was wanted"),
            };
            let row = log.next().unwrap();
            if row.word_at(0) == "call" {
                assert_eq!(params.to_string().replace(kind.direction(), "D"), row.nth(1).to_string().replace(kind.direction(), "D"));
                next = it.brought(row.nth(2))?;
                continue;
            }
            let (headers, body) = it.request(method, params, is_told);
            let headers = Json::Map(Map(headers.into_iter().map(|(name, it)| (name.to_lowercase(), it.into())).collect()));
            assert_eq!(headers.to_string(), row.nth(1).to_string().to_lowercase());
            let short = ["reaction", "image", "sticker"][kind as usize];
            assert_eq!(body.replace(Json::from(kind.direction()).to_string().trim_matches('"'), &format!("<{short}>")), row.word_at(2));
            if let Some(problem) = refusal(u16::try_from(row.nth(3).int().unwrap()).unwrap()) {
                return Err(problem);
            }
            let mut result = Json::Null;
            if !is_told {
                let mut reply = it.answer(row.word_at(4));
                let read = row.word_at(6).as_bytes().chunks(11).find_map(|bytes| reply.read(bytes));
                result = read.unwrap_or_else(|| reply.end())?;
            }
            if method == "initialize" {
                it.session = Some(row.word_at(5).to_owned()).filter(|it| !it.is_empty());
            }
            next = it.brought(&result)?;
        }
    }

    #[test]
    fn a_picture_that_is_never_done_is_let_go_of_and_never_asked_for_again() {
        let mut it = Drawing::new(artroom(), Some((PictureKind::Image, "x"))).unwrap();
        let tools = json!({"generate_image": tool(&[]), "get_task": tool(&["task_id", "project_id"])});
        let Next::Call("tools/call", first) = it.begin_with(&tools).unwrap() else { panic!() };
        assert_eq!(first.get_str("name"), Some("generate_image"));
        let still = json!({"task_id": "t1", "status": "queued", "project_id": "p"});
        for _ in 0..LOOKS {
            assert_eq!(it.brought(&still), Ok(Next::Wait(PAUSE)));
            let Next::Call(_, asked) = it.again().unwrap() else { panic!() };
            assert_eq!(asked, json!({"name": "get_task", "arguments": json!({"task_id": "t1", "project_id": "p"})}));
        }
        assert_eq!(it.brought(&still), Err(Timeout));
    }

    #[test]
    fn a_picture_is_fetched_from_the_services_own_place_alone() {
        let it = artroom();
        for good in ["https://example.org/a", "HTTPS://cdn.Example.org:443/a?b=c#d", "https://a.b.example.org"] {
            assert!(it.is_ours(good), "{good}");
        }
        for bad in [
            "http://example.org/a",
            "https://badexample.org/a",
            "https://example.org.evil.com/a",
            "https://me@example.org/a",
            "https://example.org@evil.com/a",
            "https://evil.com\\.example.org/a",
            "https://evil.com%2f.example.org/a",
            "https://evil.com?.example.org",
            "https://evil.com#.example.org",
            "https://example.org:8443/a",
            "https://127.0.0.1/a",
            "https://example.org/a b",
            "https://",
            "",
            "é",
        ] {
            assert!(!it.is_ours(bad), "{bad}");
        }
    }

    #[test]
    fn a_sign_in_is_the_persons_own_and_is_taken_once() {
        let service = Service { client_id: "up link".into(), ..artroom() };
        assert!(SignIn::new(artroom()).is_none(), "the service knows no such client");
        fix(&(0..64).collect::<Vec<_>>());
        let mut it = SignIn::new(service.clone()).unwrap();
        let (state, verifier) = (it.state.clone(), it.verifier.clone());
        assert_ne!(state, verifier);
        let url = it.url();
        let start = "https://api.example.org/api/www/oauth/authorize?client_id=up+link&response_type=code\
                     &redirect_uri=http%3A%2F%2F127.0.0.1%3A53943%2Fartroom%2Fcallback\
                     &resource=https%3A%2F%2Fimages.example.org%2Fmcp&code_challenge_method=S256&code_challenge=";
        assert!(url.starts_with(start), "{url}");
        assert!(url.ends_with(&format!("&state={state}")) && !url.contains(&verifier));
        let back = format!("/artroom/callback?code=c%2F1&state={state}");
        for (method, host, target) in [
            ("POST", HERE, back.as_str()),
            ("GET", "localhost:53943", &back),
            ("GET", "127.0.0.1:1", &back),
            ("GET", HERE, "/artroom/callback?code=c&state=x"),
            ("GET", HERE, "/artroom/callback?code=c"),
            ("GET", HERE, &format!("/other/callback?code=c&state={state}")),
            ("GET", HERE, &format!("/artroom/callback?state={state}")),
            ("GET", HERE, &format!("{back}&state={state}")),
            ("GET", HERE, &format!("{back}&code=d")),
            ("GET", HERE, "/artroom/callback"),
        ] {
            assert_eq!(it.came(method, host, target), None, "{method} {host} {target}");
        }
        assert_eq!(it.came("GET", HERE, &back), Some(Some("c/1".into())));
        assert_eq!(it.came("GET", HERE, &back), None);
        assert_eq!(
            it.trade("c/1"),
            format!(
                "grant_type=authorization_code&code_verifier={verifier}&code=c%2F1\
                 &redirect_uri=http%3A%2F%2F127.0.0.1%3A53943%2Fartroom%2Fcallback&client_id=up+link\
                 &resource=https%3A%2F%2Fimages.example.org%2Fmcp"
            )
        );
        let mut it = SignIn::new(service).unwrap();
        let no = format!("/artroom/callback?error=access_denied&code=c&state={}", it.state);
        assert_eq!(it.came("GET", HERE, &no), Some(None), "the person said no");
    }

    #[test]
    fn a_token_is_renewed_and_kept_as_it_was() {
        let service = Service { client_id: "uplink fixture".into(), ..artroom() };
        for row in recorded("trades").rows() {
            assert_eq!(format!("{} {}", trade_url(&service), renewal(&service, "old one/+")), row.word_at(2));
            let kept = grant(row.word_at(1), Some("old one/+"), 0).filter(|_| row.nth(0).int() == Some(200));
            // It was recorded with the seconds that were left.
            assert_eq!(kept.map(|it| it.replace("000}", "}")).as_deref(), row.nth(3).str(), "{row}");
        }
        let kept = |expires: Json| json!({"access": "a", "refresh": Json::Null, "expires": expires}).to_string();
        assert!(is_stale(&kept(130_000.into()), 100_000) && !is_stale(&kept(130_001.into()), 100_000));
        assert!(!is_stale(&kept(Json::Null), i64::MAX) && !is_stale("", 0));
        assert!(is_token("abc") && !is_token("") && !is_token("a b") && !is_token("a\n"));
    }

    #[test]
    fn codex_is_started_for_one_service_and_signs_in_on_its_page_alone() {
        let it = artroom();
        let name = it.codex_name("0xAB");
        assert_eq!(name, it.codex_name("0xab"));
        assert!(name.starts_with("uplink_artroom_") && name.len() == 35 && name != it.codex_name(""));
        let [first, stdio, _, store, _, settings] = it.codex_settings("0xab");
        assert_eq!([first.as_str(), &stdio, &store], ["app-server", "--stdio", "mcp_oauth_credentials_store=\"keyring\""]);
        assert_eq!(
            settings,
            format!(
                "mcp_servers.{name}={{url=\"https://images.example.org/mcp\", oauth={{client_id=\"example-public-client\"}}, \
                 enabled_tools=[\"generate_image\",\"get_task_status\",\"get_task\"]}}"
            )
        );
        let page = "https://api.example.org/api/www/oauth/authorize?client_id=example-public-client&state=x";
        assert!(it.may_open(page));
        for (from, to) in
            [("https", "http"), ("api.", "evil."), ("/authorize", "/other"), ("public", "other"), ("api.", "me@api."), ("org/", "org:8443/")]
        {
            assert!(!it.may_open(&page.replacen(from, to, 1)), "{from}");
        }
        assert!(!Service { codex_client: String::new(), ..it }.may_open("https://api.example.org/api/www/oauth/authorize?client_id="));
    }

    #[test]
    fn whatever_a_service_answers_it_is_asked_so_often_at_most() {
        let mut dice = Dice(9);
        let words = ["content", "type", "text", "image", "data", "status", "result", "", "https://images.example.org/a", "https://evil.example/a"];
        let (mut waited, mut fetched) = (0, 0);
        for _ in 0..500 {
            let mut it = Drawing::new(artroom(), Some((PictureKind::Sticker, "A fox"))).unwrap();
            let (mut next, mut asked, mut drawn) = (Ok(it.begin()), 0, 0);
            loop {
                next = match next {
                    Ok(Next::Call(method, _)) => {
                        asked += 1;
                        drawn += i32::from(method == "tools/call" && it.looks == 1);
                        let tools = ["generate_image", "get_task"].map(|it| json!({"name": it})).to_vec();
                        let known = [json!({"protocolVersion": PROTOCOLS[0]}), json!({"tools": tools})];
                        let odd = json!({"task_id": dice.json(&words, 1), "content": dice.json(&words, 3), "url": dice.json(&words, 0)});
                        it.brought(known.get(asked - 1).unwrap_or(&odd))
                    }
                    Ok(Next::Tell(_)) => it.brought(&Json::Null),
                    Ok(Next::Wait(_)) => {
                        waited += 1;
                        it.again()
                    }
                    Ok(Next::Fetch(url)) => {
                        assert!(url.starts_with("https://images.example.org/"));
                        fetched += 1;
                        break;
                    }
                    _ => break,
                };
            }
            assert!(asked <= 2 + PAGES as usize + 1 + LOOKS as usize && drawn <= 1);
        }
        assert!(waited > 0 && fetched > 0);
    }

    #[test]
    fn an_answer_is_only_read_so_far() {
        let it = Drawing::new(artroom(), None).unwrap();
        for kind in ["application/json", "text/event-stream"] {
            let mut reply = it.answer(kind);
            assert_eq!(reply.read(&vec![b'x'; MOST]), None);
            let more = reply.read(&vec![b'x'; MOST + 1]);
            assert_eq!(more, Some(Err(Invalid)), "{kind}");
        }
        // Whatever is nested in it, no more than so deep is looked at.
        let mut deep = json!({"b64_json": "AAAA"});
        for _ in 0..12 {
            deep = json!({"content": vec![deep]});
        }
        let mut parts = Vec::new();
        gather(deep, 0, &mut parts);
        assert_eq!(parts.len(), 5);
    }
}
