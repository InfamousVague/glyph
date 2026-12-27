//! Marketplace reply shapes used both for fresh responses and for records on disk.
//! Unknown fields are ignored. Malformed optional rows never hide their neighbours.
use super::{
    asks::{self, Ask, MarketOp},
    shop::market_place,
};
use crate::{
    calls, json,
    json::{Json, Map},
    names, wire,
};
use std::fmt::Write;

names! {
    pub enum MarketRole { Open, Submitting, Reporting, Reviewing }
    pub enum MarketBadRoute { Package, Submission, Plugin, Report, Developer, Host, Number }
    pub enum MarketModel {
        Info, Entry, Catalog, Note, Submission, Plugin, Mine, Review, Queue, Previous, Asked, Developer,
        Item, Report, SealedReport, Draft, DraftShot, Withdrawals
    }
}
wire! {
    pub struct MarketStart {
        pub role: MarketRole,
        pub bad: Option<MarketBadRoute>,
        pub proof: bool,
        pub signature: String,
    }
    pub struct MarketCounts {
        pub waiting: i64,
        pub reports: i64,
        pub abuse: i64,
    }
}

fn numbers(input: &Json, strict: bool) -> Json {
    let mut result = Map::default();
    for (k, v) in input.members() {
        if let Some(n) = if strict { v.int() } else { v.whole() } {
            result.set(k, n);
        }
    }
    Json::Map(result)
}

fn maps<'a>(v: &'a Json, k: &str) -> impl Iterator<Item = &'a Json> {
    v.get(k).and_then(Json::list).unwrap_or_default().iter().filter(|row| row.map().is_some())
}
fn rows(v: &Json, k: &str, kind: MarketModel) -> Json {
    Json::List(maps(v, k).filter_map(|row| model(kind, row)).collect())
}

fn model(kind: MarketModel, v: &Json) -> Option<Json> {
    use MarketModel::*;
    let field = |name: &str| v.get(name).unwrap_or(&Json::Null);
    let maybe = |name: &str| v.get_str(name);
    let text = |name: &str| maybe(name).unwrap_or_default();
    let count = |name: &str| field(name).whole().unwrap_or_default();
    let flag = |name: &str| field(name).bool() == Some(true);
    let strings = |name: &str| Json::List(field(name).list().unwrap_or_default().iter().filter(|v| v.text().is_some()).cloned().collect());
    Some(match kind {
        Info => {
            let mut info = json!({"market":field("market").whole().unwrap_or(1),"format":text("format")}).into_map();
            let formats = strings("formats");
            if formats.list().is_some_and(|all| !all.is_empty()) {
                info.set("formats", formats);
            }
            info.set("open", flag("open"));
            info.set("limits", numbers(field("limits"), true));
            for k in ["labels", "shelves", "hues", "permissions"] {
                info.set(k, strings(k));
            }
            Json::Map(info)
        }
        Entry => {
            let item = super::market::Entry::read(v)?;
            json!({"id":item.id,"version":item.version,"sha256":item.sha256,"size":count("size"),
                "approval":item.approval.json(),"listedAt":item.listed_at,"updatedAt":item.updated_at})
        }
        Catalog => json!({"v":field("v").whole().unwrap_or(1),"at":count("at"),"plugins":rows(v,"plugins",Entry)}),
        Note => json!({"at":count("at"),"by":maybe("by").unwrap_or("reviewer"),"text":text("text"),"status":maybe("status")}),
        Submission => {
            let revoked = field("revoked");
            let shots: Vec<_> = maps(v, "shots").filter_map(|shot| Some(json!({"sha256":shot.get_str("sha256")?,"mime":"image/png"}))).collect();
            json!({
                "sid":text("sid"),"plugin":text("plugin"),"version":text("version"),"sha256":text("sha256"),
                "size":count("size"),"status":maybe("status").unwrap_or("submitted"),"name":text("name"),
                "tagline":text("tagline"),"description":text("description"),"symbol":maybe("symbol").unwrap_or("puzzle"),
                "hue":maybe("hue").unwrap_or("slate"),"shelf":maybe("shelf").unwrap_or("tools"),
                "labels":strings("labels"),"permissions":strings("permissions"),"links":strings("links"),
                "developer":maybe("developer"),"support":maybe("support"),"whatsNew":maybe("whatsNew"),"minApp":maybe("minApp"),
                "submittedAt":count("submittedAt"),"updatedAt":count("updatedAt"),"notes":rows(v,"notes",Note),
                "shots":shots,"list":maybe("list").unwrap_or("now"),"listing":maybe("listing"),
                "revoked":revoked.map().map(|_|json!({"at":revoked.get("at").and_then(Json::whole),"why":revoked.get_str("why")}))
            })
        }
        Plugin => json!({"id":text("id"),"listing":maybe("listing").unwrap_or("none"),"current":maybe("current"),"by":maybe("by"),
            "note":maybe("note"),"noteAt":field("noteAt").whole()}),
        Mine => json!({"blocked":flag("blocked"),"submissions":rows(v,"submissions",Submission),"plugins":rows(v,"plugins",Plugin)}),
        Review => {
            let mut review = model(Submission, v)?.into_map();
            review.set("developerId", text("developerId"));
            for k in ["verified", "blocked", "isUpdate"] {
                review.set(k, flag(k));
            }
            review.set("newPermissions", strings("newPermissions"));
            review.set("again", flag("again"));
            Json::Map(review)
        }
        Queue => json!({"open":rows(v,"open",Review),"recent":rows(v,"recent",Review),"counts":numbers(field("counts"),false)}),
        Previous => json!({"version":maybe("version")?,"sha256":maybe("sha256")?,"package":maybe("package")?}),
        Asked => json!({"sid":text("sid"),"version":text("version"),"sha256":text("sha256"),"package":maybe("package")?,
            "note":text("note"),"status":maybe("status").unwrap_or("changes_requested")}),
        Developer => json!({"id":text("id"),"username":maybe("username"),"blocked":flag("blocked"),"plugins":count("plugins"),
            "submissions":count("submissions"),"firstAt":count("firstAt")}),
        Item => json!({"submission":model(Review,field("submission"))?,"package":text("package"),"previous":model(Previous,field("previous")),
            "asked":model(Asked,field("asked")),"history":rows(v,"history",Submission),"developer":model(Developer,field("developer"))?}),
        Report => json!({"rid":text("rid"),"plugin":text("plugin"),"version":text("version"),"reason":maybe("reason").unwrap_or("other"),
            "text":text("text"),"username":maybe("username"),"verified":flag("verified"),"at":count("at"),"done":flag("done"),"doneAt":field("doneAt").whole()}),
        SealedReport => {
            json!({"rid":maybe("rid")?,"sealed":maybe("sealed")?,"at":field("at").int()?,"done":flag("done"),"doneAt":field("doneAt").int()})
        }
        Draft => super::market_device::draft_fields(v, None, "/", &[]).0,
        DraftShot => {
            let mut fields = Map::default();
            for key in ["keep", "path"] {
                if let Some(value) = maybe(key) {
                    fields.set(key, value);
                }
            }
            Json::Map(fields)
        }
        Withdrawals => json!({"revoked":maps(v,"revoked").cloned().collect::<Vec<_>>(),"retired":maps(v,"retired").cloned().collect::<Vec<_>>()}),
    })
}

/// Unwrap only the route's own result after transport status, byte and entry limits passed.
pub(super) fn response(op: MarketOp, data: Map) -> Json {
    use MarketOp::*;
    let v = Json::Map(data);
    let field = |name: &str| v.get(name).unwrap_or(&Json::Null);
    let (kind, row) = match op {
        Info => (MarketModel::Info, &v),
        Catalog => (MarketModel::Catalog, &v),
        Mine => (MarketModel::Mine, &v),
        Submit | Submission | Withdraw => (MarketModel::Submission, field("submission")),
        Queue => (MarketModel::Queue, &v),
        Review => (MarketModel::Item, &v),
        Decide => (MarketModel::Review, field("submission")),
        List | Revoke => (MarketModel::Plugin, field("plugin")),
        Block => (MarketModel::Developer, field("developer")),
        Reports => return json!({"reports":rows(&v,"reports",MarketModel::Report)}),
        PeopleReports => return json!({"reports":rows(&v,"reports",MarketModel::SealedReport)}),
        Report | ReportPerson => return json!({"id":v.get_str("id").unwrap_or_default()}),
        Code => return json!({"code":v.get_str("code").unwrap_or_default()}),
        _ => return v,
    };
    model(kind, row).unwrap_or_default()
}

fn path(place: &str, segments: Vec<&str>) -> Option<String> {
    let (scheme, rest) = place.split_once("://")?;
    let (host, base) = rest.split_once('/')?;
    let mut parts: Vec<_> = base.split('/').map(String::from).collect();
    let mut trailing = false;
    for part in segments {
        trailing = matches!(part, "." | "..");
        if part == "." {
            continue;
        }
        if part == ".." {
            parts.pop();
            continue;
        }
        let mut escaped = String::with_capacity(part.len());
        for ch in part.bytes() {
            if ch.is_ascii_alphanumeric() || b"-._~!$&'()*+,;=:@".contains(&ch) {
                escaped.push(ch as char);
            } else {
                write!(escaped, "%{ch:02X}").ok()?;
            }
        }
        parts.push(escaped);
    }
    if trailing && !parts.is_empty() {
        parts.push(String::new());
    }
    Some(format!("{scheme}://{host}/{}", parts.join("/")))
}

// The caller already has the reviewed package and approvals in their wire forms.
// In particular, do not decode and re-encode a package supplied for checking.
fn payload(op: MarketOp, fields: &Json) -> Json {
    let text = |name| fields.get_str(name).unwrap_or_default().to_owned();
    let flag = |name| fields.get(name).and_then(Json::bool) == Some(true);
    let note = fields.get_str("note").map(str::to_owned);
    let ask = match op {
        MarketOp::Report => Ask::Report {
            plugin: text("plugin"),
            version: text("version"),
            reason: text("reason"),
            text: text("text"),
            username: fields.get_str("username").map(str::to_owned),
        },
        MarketOp::ReportPerson => Ask::ReportPerson(text("sealed")),
        MarketOp::List => Ask::List { plugin: String::new(), is_listed: flag("listed"), note },
        MarketOp::Block => Ask::Block { developer: String::new(), is_blocked: flag("blocked"), note, unlist: flag("unlist") },
        MarketOp::Settle => Ask::Settle(String::new()),
        MarketOp::SettlePerson => Ask::SettlePerson(String::new()),
        MarketOp::Code => Ask::Code,
        MarketOp::Decide => {
            return asks::decision_body(
                &text("decision"),
                &text("note"),
                fields.get("approval").filter(|v| v.map().is_some()).cloned(),
                fields.get("revokes").and_then(Json::list).unwrap_or_default().to_vec(),
            );
        }
        _ => return Json::Null,
    };
    ask.body().unwrap_or_default()
}

calls! {
    now {
        /// Check the route before prompting for identity or a wallet delegation.
        /// As in the released app, a malformed name takes precedence over the hub.
        pub fn market_start(op: MarketOp, hub: &str, id: &str, number: i64, reviewer: bool) -> MarketStart {
            use MarketBadRoute as Bad;
            use MarketOp::*;
            let bad = if op.route(id, 0).is_none() {
                Some(match op {
                    Package | Shot => Bad::Package,
                    List | Revoke => Bad::Plugin,
                    Settle | SettlePerson => Bad::Report,
                    Block => Bad::Developer,
                    _ => Bad::Submission,
                })
            } else if market_place(hub).is_none() {
                Some(Bad::Host)
            } else if !market_number(number) {
                Some(Bad::Number)
            } else {
                None
            };
            let role = market_role(op);
            let proof = bad.is_none() && reviewer && role != MarketRole::Open;
            MarketStart { role, bad, proof, signature: asks::SIGNATURE.into() }
        }
        pub fn market_role(op: MarketOp) -> MarketRole {
            use MarketOp::*;
            match op {
                _ if op.is_open() => MarketRole::Open,
                Report | ReportPerson => MarketRole::Reporting,
                Code | Submit | Check | Mine | Submission | SubmissionPackage | SubmissionShot | Withdraw => MarketRole::Submitting,
                _ => MarketRole::Reviewing,
            }
        }
        pub fn market_upload(keep: Option<&str>, bytes: Option<Vec<u8>>) -> String {
            asks::upload(keep, &bytes.unwrap_or_default()).to_string()
        }
        // A package may be many megabytes. Only its publication choice needs a round trip.
        pub fn market_listing_time(listed: bool) -> String { asks::listing_time(listed).into() }
        pub fn market_payload(op: MarketOp, fields: &str) -> String {
            payload(op, &Json::read(fields).unwrap_or_default()).to_string()
        }
        pub fn market_path(hub: &str, segments: Vec<&str>) -> Option<String> {
            path(&market_place(hub)?, segments)
        }
        pub fn market_number(number: i64) -> bool { u32::try_from(number).is_ok() }
        pub fn market_model(kind: MarketModel, raw: &str) -> Option<String> {
            Some(model(kind, &Json::read(raw)?)?.to_string())
        }
        pub fn market_counts(raw: &str) -> MarketCounts {
            let counts = Json::read(raw).unwrap_or_default();
            let n = |key| counts.get(key).and_then(Json::whole).unwrap_or_default();
            MarketCounts { waiting: n("submitted").wrapping_add(n("in_review")), reports: n("reports"), abuse: n("abuse") }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Recorded through the Dart readers and Uri.replace before switching them.
    #[test]
    fn released_models_and_market_paths() {
        let cases = Json::read(include_str!("../../vectors/market_models_v1.json")).unwrap();
        for row in cases.list().unwrap() {
            let row = row.list().unwrap();
            let name = row[0].str().unwrap();
            let got = match name {
                "path" => {
                    let parts = row[1].list().unwrap().iter().map(|it| it.str().unwrap()).collect();
                    Json::from(market_path("wss://relay.test/hub", parts))
                }
                _ => {
                    let kind = if name == "sealed" { MarketModel::SealedReport } else { MarketModel::named(name).unwrap() };
                    model(kind, &row[1]).unwrap_or_default()
                }
            };
            assert_eq!(got, row[2], "{name} from {}", row[1]);
        }
    }

    #[test]
    fn reply_uses_its_own_envelope_and_rejects_incomplete_sealed_rows() {
        let reply = json!({
            "sid":"ignored",
            "submission":json!({"sid":"sent","developerId":"author"}),
            "plugin":json!({"id":"pack"}),
            "reports":json!([false, json!({"rid":"missing"}), json!({"rid":"kept","sealed":"text","at":9i64})])
        });
        let read = |op| response(op, reply.clone().into_map());
        assert_eq!(read(MarketOp::Withdraw).get_str("sid"), Some("sent"));
        assert_eq!(read(MarketOp::Decide).get_str("developerId"), Some("author"));
        assert_eq!(read(MarketOp::List).get_str("id"), Some("pack"));
        assert_eq!(read(MarketOp::Reports).get("reports").unwrap().list().unwrap().len(), 2);
        let sealed = read(MarketOp::PeopleReports);
        let reports = sealed.get("reports").unwrap().list().unwrap();
        assert_eq!(reports.len(), 1);
        assert_eq!(reports[0].get_str("rid"), Some("kept"));
        assert_eq!(read(MarketOp::Revoked), reply);
    }

    #[test]
    fn recorded_market_validation_and_failures() {
        use super::super::shop::market_response;
        let file = Json::read(include_str!("../../vectors/market_requests_v9.json")).unwrap();
        let rows = |key| file.get(key).unwrap().list().unwrap();
        for row in rows("routes") {
            let row = row.list().unwrap();
            let op = MarketOp::named(row[0].str().unwrap()).unwrap();
            let plan = market_start(op, "wss://relay.test/hub", row[1].str().unwrap(), 0, true);
            assert_eq!(plan.bad.is_some(), row[2].str() == Some("bad_request"));
            assert_eq!(plan.proof, plan.bad.is_none() && !op.is_open());
        }
        assert_eq!(market_start(MarketOp::Review, "ws://relay.test", "bad", 0, true).bad, Some(MarketBadRoute::Submission));
        assert_eq!(market_start(MarketOp::Queue, "ws://relay.test", "", 0, true).bad, Some(MarketBadRoute::Host));
        for row in rows("replies") {
            let row = row.list().unwrap();
            let no = market_response(MarketOp::Queue, 429, row[0].str().unwrap().as_bytes().to_vec(), true).failure.unwrap();
            assert_eq!(no.code, row[1].str().unwrap());
            assert_eq!(i64::from(no.status), row[2].int().unwrap());
            assert_eq!(no.relay, no.status == 429);
            if no.relay {
                assert_eq!(no.words, row[3].str().unwrap());
            }
            assert_eq!(Json::read(&no.issues).unwrap().list().unwrap().len() as i64, row[4].int().unwrap());
        }
        let bom = rows("bom");
        let yes = market_response(MarketOp::Info, 200, bom[0].str().unwrap().as_bytes().to_vec(), false);
        assert_eq!(Json::read(&yes.said.unwrap()).unwrap().get("market"), Some(&bom[1]));
    }

    #[test]
    fn queue_counts_and_screenshot_limits() {
        let n = market_counts(r#"{"submitted":2,"in_review":3,"changes_requested":7,"reports":5,"abuse":"bad"}"#);
        assert_eq!((n.waiting, n.reports, n.abuse), (5, 5, 0));
        assert!(!market_number(-1));
        assert!(market_number(0));
        assert!(market_number(i64::from(u32::MAX)));
        assert!(!market_number(i64::from(u32::MAX) + 1));
        assert_eq!(market_path("ws://remote.test/hub", vec!["catalog"]), None);
    }
}
