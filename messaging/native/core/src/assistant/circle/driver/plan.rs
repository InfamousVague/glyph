//! One member call at a time. Each decision yields browser operations and a continuation.
//! The host holds the socket and performs the operations. It supplies only the requested reply.
use super::{BrowserInput, chords, driver_clip, driver_input, driver_zoom};
use crate::json::Json;
use crate::text::{is_gap, units};
use crate::{calls, json, names, wire};
use DriverOp as Op;
use DriverPhase as Phase;

names! {
    pub enum DriverPhase { Begin, Point, Keys, Scrolled, Read, Form, Revealed, Text, Address, Navigated, Loaded, History, Revisited, Metrics, Picture, Jpeg, Kept, Created, Complete }
    pub enum DriverOp { Send, Optional, Root, Evaluate, Normalize, Pause, Until, RepeatKey, Settle, Sync, Create, Activate, Forget, Keep }
}
wire! {
    pub struct DriverCommand {
        pub op:DriverOp, pub method:String, pub data:String, pub delay:i64, pub limit:i64, pub interval:i64,
    }
    pub struct DriverRequest {
        pub name:String,pub input:String,pub carry:String,pub tab:String,pub target:String,pub url:String,pub mac:bool,
    }
    pub struct DriverPlan {
        pub commands:Vec<DriverCommand>,pub next:DriverPhase,pub carry:String,
        pub error:Option<String>,pub blocks:Option<String>,pub changes:bool,pub opened:Option<String>,
    }
}

fn text(block: impl Into<String>) -> Json {
    let content: String = block.into();
    json!({"type":"text","text":content})
}

fn field<'a>(object: &'a Json, key: &str) -> &'a Json {
    object.get(key).unwrap_or(&Json::Null)
}
fn value(it: &Json, key: &str) -> String {
    it.get(key).filter(|v| !v.is_null()).map(Json::displayed).unwrap_or_default()
}
fn stale(reference: &str) -> String {
    format!("Error: {reference} is stale or not found on the current page. Re-read the page to get fresh references.")
}
fn ref_of(target: &Json) -> Result<&str, String> {
    target
        .get_str("ref")
        .filter(|_| target.get_str("type") == Some("ref"))
        .ok_or_else(|| r#"Error: This needs a target of {"type": "ref", "ref": "ref_N"} from read_page or find."#.into())
}

struct Point {
    x: f64,
    y: f64,
    what: String,
    over: Option<String>,
}
impl Point {
    fn of(target: &Json, refs: bool, reply: &Json) -> Result<Self, String> {
        if target.get_str("type") == Some("coordinate") {
            let (x, y) = (field(target, "x"), field(target, "y"));
            let what = format!("({x}, {y})");
            let (Some(x), Some(y)) = (x.real(), y.real()) else {
                return Err("Error: A coordinate target needs numbers x and y.".into());
            };
            if !(0.0..1280.).contains(&x) || !(0.0..800.).contains(&y) {
                return Err(format!("Error: {what} is outside the viewport, which is 1280×800 pixels."));
            }
            return Ok(Self { x, y, what, over: None });
        }
        if refs && target.get_str("type") == Some("ref") {
            let reference = ref_of(target)?;
            if field(reply, "w").real() == Some(0.) && field(reply, "h").real() == Some(0.) {
                return Err(format!("Error: {reference} has no size on the page (it is hidden). Read the page again, or use a coordinate."));
            }
            let (Some(x), Some(y)) = (field(reply, "x").real(), field(reply, "y").real()) else {
                return Err(stale(reference));
            };
            return Ok(Self { x: x.clamp(0., 1279.), y: y.clamp(0., 799.), what: format!("element {reference}"), over: reply.get_text("over") });
        }
        Err(if refs {
            r#"Error: target must be {"type": "coordinate", "x": …, "y": …} or {"type": "ref", "ref": "ref_N"}."#
        } else {
            r#"Error: target must be {"type": "coordinate", "x": …, "y": …} here."#
        }
        .into())
    }
    fn covered(&self, verb: &str) -> String {
        self.over.as_ref().map(|what| format!(" Something else lies over its middle ({what}), so {verb}.")).unwrap_or_default()
    }
}

impl DriverPlan {
    fn new() -> Self {
        Self { commands: vec![], next: Phase::Complete, carry: String::new(), error: None, blocks: None, changes: true, opened: None }
    }
    fn do_it(&mut self, op: Op, method: &str, data: impl Into<String>) {
        self.commands.push(DriverCommand { op, method: method.into(), data: data.into(), delay: 0, limit: 0, interval: 0 });
    }
    fn wait(&mut self, op: Op, what: &str, delay: i64, limit: i64, interval: i64) {
        self.commands.push(DriverCommand { op, method: String::new(), data: what.into(), delay, limit, interval });
    }
    fn settle(&mut self) {
        self.wait(Op::Settle, "", 150, 10_000, 50);
    }
    fn send(&mut self, method: &str, params: Json) {
        self.do_it(Op::Send, method, params.to_string());
    }
    fn evaluate(&mut self, expression: impl AsRef<str>, next: Phase) {
        let prelude = include_str!("references.js");
        self.do_it(Op::Evaluate, "", format!("(() => {{ {prelude}\nreturn ({}); }})()", expression.as_ref()));
        self.next = next;
    }
    fn tell(&mut self, words: impl Into<String>) {
        self.blocks = Some(json!([text(words)]).to_string());
    }
    fn after(&mut self, words: impl Into<String>) {
        self.settle();
        self.tell(words);
    }
    fn move_to(&mut self, x: f64, y: f64, mods: i64, buttons: i64) {
        self.send(
            "Input.dispatchMouseEvent",
            json!({"type":"mouseMoved","x":x,"y":y,"modifiers":mods,"buttons":buttons}).and("button", (buttons == 1).then_some("left")),
        );
    }
    fn button(&mut self, p: &Point, press: bool, button: &str, count: i64, mods: i64) {
        let buttons = if !press {
            0
        } else {
            match button {
                "right" => 2,
                "middle" => 4,
                _ => 1,
            }
        };
        self.send("Input.dispatchMouseEvent",json!({"type":if press{"mousePressed"}else{"mouseReleased"},"x":p.x,"y":p.y,"button":button,"buttons":buttons,"clickCount":count,"modifiers":mods}));
    }
    fn press(&mut self, chord: &str, mac: bool, hold: i64) -> Result<(), String> {
        let events = chords::driver_chord(chord, mac);
        if let Some(error) = events.error {
            return Err(error);
        }
        for event in events.down {
            self.do_it(Op::Send, "Input.dispatchKeyEvent", event);
        }
        if hold > 0
            && let Some(repeat) = events.repeat
        {
            self.wait(Op::RepeatKey, &repeat, hold.min(500), hold, 33);
        }
        for event in events.up {
            self.do_it(Op::Send, "Input.dispatchKeyEvent", event);
        }
        Ok(())
    }

    fn mouse(&mut self, name: &str, input: &Json, action: &BrowserInput, phase: Phase, reply: &Json) -> Result<(), String> {
        let target = field(input, "target");
        let refs = matches!(name, "left_click" | "double_click" | "triple_click" | "right_click" | "middle_click" | "hover");
        if refs && target.get_str("type") == Some("ref") && phase == Phase::Begin {
            let reference = Json::from(ref_of(target)?);
            self.evaluate(format!("({})({reference})", include_str!("point.js")), Phase::Point);
            return Ok(());
        }
        if name == "left_click_drag" {
            let from = Point::of(field(input, "from"), false, reply)?;
            let to = Point::of(target, false, reply)?;
            self.move_to(from.x, from.y, 0, 0);
            self.button(&from, true, "left", 1, 0);
            for i in 1..=10 {
                let between = |a: f64, b: f64| a + (b - a) * f64::from(i) / 10.;
                self.move_to(between(from.x, to.x), between(from.y, to.y), 0, 1);
            }
            self.button(&to, false, "left", 1, 0);
            self.after(format!("Dragged from {} to {}.", from.what, to.what));
            return Ok(());
        }
        let p = Point::of(target, refs, reply)?;
        match name {
            "hover" => {
                self.move_to(p.x, p.y, 0, 0);
                self.after(format!("Hovered over {}.{}", p.what, p.covered("the pointer is over that")));
            }
            "mouse_move" => {
                self.move_to(p.x, p.y, 0, 0);
                self.tell(format!("Moved the pointer to {}.", p.what));
            }
            "left_mouse_down" | "left_mouse_up" => {
                let down = name == "left_mouse_down";
                self.move_to(p.x, p.y, 0, i64::from(!down));
                self.button(&p, down, "left", 1, 0);
                if !down {
                    self.settle();
                }
                self.tell(format!("{} the left button at {}.", if down { "Pressed" } else { "Released" }, p.what));
            }
            "scroll" => {
                let dir = input.get("scroll_direction").filter(|v| !v.is_null()).map(Json::displayed).unwrap_or_else(|| "down".into());
                if !action.valid_direction {
                    return Err(format!("Error: scroll_direction must be up, down, left or right, not \"{dir}\"."));
                }
                if phase == Phase::Scrolled {
                    self.tell(format!(
                        "Scrolled {dir} by {} at {}; the page is now scrolled to ({}, {}).",
                        action.scroll,
                        p.what,
                        field(reply, "x"),
                        field(reply, "y")
                    ));
                } else {
                    self.move_to(p.x, p.y, 0, 0);
                    self.send(
                        "Input.dispatchMouseEvent",
                        json!({"type":"mouseWheel","x":p.x,"y":p.y,"deltaX":action.dx,"deltaY":action.dy,"modifiers":0}),
                    );
                    self.wait(Op::Pause, "", 250, 0, 0);
                    self.evaluate("({x: Math.round(scrollX), y: Math.round(scrollY)})", Phase::Scrolled);
                }
            }
            _ => {
                self.move_to(p.x, p.y, action.modifiers, 0);
                for count in 1..=action.clicks {
                    self.button(&p, true, &action.button, count, action.modifiers);
                    self.button(&p, false, &action.button, count, action.modifiers);
                }
                let verb = match name {
                    "right_click" => "Right-clicked",
                    "middle_click" => "Middle-clicked",
                    "double_click" => "Double-clicked",
                    "triple_click" => "Triple-clicked",
                    _ => "Clicked",
                };
                self.after(format!("{verb} {}.{}", p.what, p.covered("that is what got the click")));
            }
        }
        Ok(())
    }
    fn keys(&mut self, request: &DriverRequest, input: &Json, action: &BrowserInput) -> Result<(), String> {
        let raw = value(input, "text");
        let s = units::trim(&raw);
        let secs = action.seconds;
        let time = if secs.fract() == 0. { format!("{secs:.0}") } else { tenths(secs) };
        match request.name.as_str() {
            "type" => {
                if raw.is_empty() {
                    return Err("Error: No text was given to type.".into());
                }
                for (i, part) in raw.split('\n').enumerate() {
                    if i > 0 {
                        self.press("Enter", request.mac, 0)?;
                    }
                    if !part.is_empty() {
                        self.send("Input.insertText", json!({"text":part}));
                    }
                }
                self.after(format!("Typed {} characters.", units::length(&raw)));
            }
            "key" => {
                if s.is_empty() {
                    return Err("Error: No key was given.".into());
                }
                // Bound the event list even for a long sequence with the maximum repeat count.
                let chords = s.split(is_gap).filter(|it| !it.is_empty()).collect::<Vec<_>>();
                let start = request.carry.parse::<usize>().unwrap_or_default();
                let total = chords.len().saturating_mul(action.repeat as usize);
                for i in start..total {
                    if self.commands.len() >= 128 {
                        self.carry = i.to_string();
                        self.next = Phase::Keys;
                        return Ok(());
                    }
                    self.press(chords[i % chords.len()], request.mac, 0)?;
                }
                let times = if action.repeat > 1 { format!(" {} times", action.repeat) } else { String::new() };
                self.after(format!("Pressed {s}{times}."));
            }
            "hold_key" => {
                self.press(s, request.mac, action.wait_ms)?;
                self.after(format!("Held {s} for {time} seconds."));
            }
            _ => {
                self.wait(Op::Pause, "", action.wait_ms, 0, 0);
                self.tell(format!("Waited {time} seconds."));
            }
        }
        Ok(())
    }
    fn navigate(&mut self, request: &DriverRequest, input: &Json, phase: Phase, reply: &Json) -> Result<(), String> {
        let raw = value(input, "url");
        let raw = units::trim(&raw);
        if raw.is_empty() {
            return Err("Error: navigate needs a url.".into());
        }
        let word = raw.to_lowercase();
        match phase {
            Phase::Begin => match word.as_str() {
                "back" | "forward" => {
                    self.send("Page.getNavigationHistory", json!({}));
                    self.next = Phase::History;
                }
                "reload" => {
                    self.send("Page.reload", json!({}));
                    self.settle();
                    self.next = Phase::Revisited;
                }
                _ => {
                    let Some(url) = super::driver_address(raw) else {
                        return Err(refused());
                    };
                    self.do_it(Op::Normalize, "", url);
                    self.next = Phase::Address;
                }
            },
            Phase::Address => {
                let Some(url) = reply.str() else {
                    return Err(refused());
                };
                self.send("Page.navigate", json!({"url":url}));
                self.carry = url.to_owned();
                self.next = Phase::Navigated;
            }
            Phase::Navigated => {
                let url = &request.carry;
                let result = reply;
                if let Some(err) = result.get_str("errorText").filter(|s| !s.is_empty()) {
                    if err.contains("ERR_ABORTED") {
                        return Err(format!("Error: Navigation to {url} was stopped (it may be a download, which this browser does not keep)."));
                    }
                    return Err(format!("Error: Navigation to {url} failed: {err}."));
                }
                if let Some(loader) = result.get_str("loaderId") {
                    self.wait(Op::Until, &format!("{loader}:DOMContentLoaded"), 30000, 0, 0);
                    self.carry = json!({"url":url.as_str(),"loader":loader}).to_string();
                    self.next = Phase::Loaded;
                } else {
                    self.after(format!("Navigated to {url}."));
                }
            }
            Phase::Loaded => {
                let carried = Json::read(&request.carry).unwrap_or_default();
                let url = value(&carried, "url");
                if reply.bool() != Some(true) {
                    return Err(format!("Error: Navigation to {url} timed out after 30 seconds. The page may be unavailable."));
                }
                self.wait(Op::Until, &format!("{}:load", value(&carried, "loader")), 5000, 0, 0);
                self.after(format!("Navigated to {url}."));
            }
            Phase::History => {
                let index = field(reply, "currentIndex").whole().unwrap_or(0).saturating_add(if word == "back" { -1 } else { 1 });
                let Some(entry) = field(reply, "entries").list().and_then(|v| v.get(index as usize)) else {
                    return Err(format!("Error: There is no page to go {word} to in {}.", request.tab));
                };
                self.send("Page.navigateToHistoryEntry", json!({"entryId":field(entry,"id").clone()}));
                self.settle();
                self.do_it(Op::Sync, "", "");
                self.next = Phase::Revisited;
            }
            Phase::Revisited => {
                let verb = if word == "reload" { "Reloaded".into() } else { format!("Went {word} to") };
                self.tell(format!("{verb} {}.", driver_clip(&request.url, 2000)));
            }
            _ => return Err(refused()),
        }
        Ok(())
    }

    fn inspect(&mut self, name: &str, input: &Json, depth: i64, phase: Phase, reply: &Json) -> Result<(), String> {
        match phase {
            Phase::Begin=>match name {
                "read_page"|"find"=>{
                    let find=name=="find";
                    let query=value(input,"query");
                    let query=units::trim(&query);
                    if find&&query.is_empty(){return Err("Error: find needs a query.".into());}
                    let args=json!({"filter":if find{Json::from("all")}else{field(input,"filter").clone()},"depth":depth,"ref":if find{Json::Null}else{field(input,"ref").clone()},"query":find.then_some(query),"most":50000});
                    self.evaluate(format!("({})({args})",include_str!("read.js")),Phase::Read);
                }
                "get_page_text"=>self.evaluate("(() => { const m = document.querySelector('main, [role=main], article'); const el = m && (m.innerText || '').trim().length > 200 ? m : document.body; return el ? el.innerText : ''; })()",Phase::Text),
                "scroll_to"=>{
                    let reference=Json::from(ref_of(field(input,"target"))?);
                    self.evaluate(format!(r#"U.get({reference}) ? (U.get({reference}).scrollIntoView({{block: "center", inline: "nearest"}}), true) : false"#),Phase::Revealed);
                }
                _=>{
                    let reference=Json::from(ref_of(field(input,"target"))?);
                    let val=field(input,"value");
                    if val.text().is_none()&&val.real().is_none()&&val.bool().is_none(){return Err("Error: value must be a string, a number or a boolean.".into());}
                    self.evaluate(format!("({})({reference}, {val})",include_str!("form.js")),Phase::Form);
                }
            },
            Phase::Read=>{
                if reply.map().is_none(){return Err(unreadable());}
                if field(reply,"stale").bool()==Some(true){return Err(stale(&field(input,"ref").displayed()));}
                self.tell(field(reply,"text").displayed());
            }
            Phase::Text=>{
                let mut newlines=0;
                let mut clean=reply.displayed();
                clean.retain(|c|{if c=='\n'{newlines+=1;}else{newlines=0;}newlines<=2});
                let clean=units::trim(&clean);
                if clean.is_empty(){self.tell("(The page has no text.)");}
                else if units::length(clean)>50_000{
                    let mut head=clean.encode_utf16().take(50_000).collect::<Vec<_>>();
                    head.extend("\n\n(The text was cut at 50,000 characters.)".encode_utf16());
                    self.blocks=Some(json!([json!({"type":"text","text":Json::Halves(head)})]).to_string());
                }else{self.tell(clean);}
            }
            Phase::Revealed=>{
                let reference=ref_of(field(input,"target"))?;
                if reply.bool()!=Some(true){return Err(stale(reference));}
                self.after(format!("Scrolled {reference} into view."));
            }
            Phase::Form=>{
                if reply.map().is_none(){return Err("Error: The element could not be set.".into());}
                if reply.get_str("error")==Some("stale"){return Err(stale(ref_of(field(input,"target"))?));}
                if !field(reply,"error").is_null(){return Err(format!("Error: {}",value(reply,"error")));}
                self.after(field(reply,"ok").displayed());
            }
            _=>return Err(unreadable()),
        }
        Ok(())
    }
    fn capture(&mut self, request: &DriverRequest, input: &Json, phase: Phase, reply: &Json) -> Result<(), String> {
        let zoom = request.name == "zoom";
        let mut clip = None;
        let mut description = format!("Screenshot of {} (1280×800).", request.tab);
        if zoom {
            let region = field(input, "region");
            let Some(values) = region.list().filter(|v| v.len() == 4).and_then(|v| v.iter().map(Json::real).collect()) else {
                return Err("Error: region must be [x0, y0, x1, y1] in viewport pixels.".into());
            };
            let Some(z) = driver_zoom(values) else {
                return Err(format!("Error: The region {} is empty within the 1280×800 viewport.", region.displayed()));
            };
            if phase == Phase::Begin {
                self.send("Page.getLayoutMetrics", json!({}));
                self.next = Phase::Metrics;
                return Ok(());
            }
            description = format!(
                "Zoomed into [{}, {}, {}, {}] of {}, {}× larger.",
                z.x.round() as i64,
                z.y.round() as i64,
                (z.x + z.width).round() as i64,
                (z.y + z.height).round() as i64,
                request.tab,
                tenths(z.scale)
            );
            let vp = reply.get("cssVisualViewport").filter(|v| !v.is_null()).unwrap_or_else(|| field(reply, "visualViewport"));
            let offset = |k| field(vp, k).real().unwrap_or_default();
            clip = Some(json!({"x":z.x+offset("pageX"),"y":z.y+offset("pageY"),"width":z.width,"height":z.height,"scale":z.scale}));
        }
        match phase {
            Phase::Begin | Phase::Metrics => {
                self.send("Page.captureScreenshot", json!({"format":"png"}).and("clip", clip.clone()));
                self.next = Phase::Picture;
                self.carry = Json::from(clip).to_string();
            }
            Phase::Picture if field(reply, "data").str().is_some_and(|data| data.len() > 1_000_000) => {
                let clip = Json::read(&request.carry).filter(|v| !v.is_null());
                self.send("Page.captureScreenshot", json!({"format":"jpeg","quality":if zoom{85}else{80}}).and("clip", clip));
                self.next = Phase::Jpeg;
            }
            Phase::Picture | Phase::Jpeg if !zoom => {
                let data = field(reply, "data").displayed();
                let ext = if phase == Phase::Picture { "png" } else { "jpg" };
                self.do_it(Op::Keep, ext, &data);
                self.next = Phase::Kept;
                self.carry = json!({"data":data,"png":phase==Phase::Picture}).to_string();
            }
            _ => {
                let (data, png) = if phase == Phase::Kept {
                    if let Some(path) = reply.str() {
                        description.push_str(&format!(" Saved at {path} (send_files can show it to the person)."));
                    }
                    let original = Json::read(&request.carry).unwrap_or_default();
                    (value(&original, "data"), field(&original, "png").bool() == Some(true))
                } else {
                    (field(reply, "data").displayed(), phase == Phase::Picture)
                };
                let source = json!({"type":"base64","media_type":if png{"image/png"}else{"image/jpeg"},"data":data});
                self.blocks = Some(json!([json!({"type":"image","source":source}), text(description)]).to_string());
            }
        }
        Ok(())
    }
    fn run(&mut self, request: &DriverRequest, phase: Phase, reply: &Json) -> Result<(), String> {
        let name = request.name.as_str();
        let input = Json::read(&request.input).unwrap_or_default();
        let action = driver_input(name, &request.input);
        match name {
            "new_tab" if phase == Phase::Begin => {
                self.do_it(Op::Create, "", "");
                self.next = Phase::Created;
            }
            "new_tab" => {
                self.opened = reply.get_text("id");
                self.do_it(Op::Activate, "", value(reply, "id"));
            }
            "list_tabs" => self.changes = false,
            "switch_tab" | "close_tab" => {
                if field(&input, "tab_id").is_null() {
                    return Err(format!("Error: {name} needs a tab_id."));
                }
                self.changes = false;
                if name == "switch_tab" {
                    self.do_it(Op::Activate, "", request.tab.as_str());
                    self.do_it(Op::Optional, "Page.bringToFront", "{}");
                } else {
                    self.do_it(Op::Root, "Target.closeTarget", json!({"targetId":request.target.as_str()}).to_string());
                    self.do_it(Op::Forget, "", request.tab.as_str());
                    self.wait(Op::Pause, "", 100, 0, 0);
                    self.do_it(Op::Sync, "", "");
                }
            }
            "navigate" => self.navigate(request, &input, phase, reply)?,
            "screenshot" | "zoom" => self.capture(request, &input, phase, reply)?,
            "key" | "type" | "hold_key" | "wait" => self.keys(request, &input, &action)?,
            "read_page" | "find" | "scroll_to" | "get_page_text" | "form_input" => self.inspect(name, &input, action.depth, phase, reply)?,
            "left_click" | "double_click" | "triple_click" | "right_click" | "middle_click" | "hover" | "mouse_move" | "left_mouse_down"
            | "left_mouse_up" | "left_click_drag" | "scroll" => self.mouse(name, &input, &action, phase, reply)?,
            _ => return Err(format!("Error: {name} is not enabled in this environment.")),
        }
        Ok(())
    }
}

fn refused() -> String {
    "Error: Navigation refused. Only http and https URLs are allowed.".into()
}
fn unreadable() -> String {
    "Error: The page could not be read.".into()
}

// Dart prints exact half-way cases away from zero. Other inputs round from the actual binary value.
fn tenths(value: f64) -> String {
    if value.fract() == 0.25 || value.fract() == 0.75 { format!("{:.1}", (value * 10.).round() / 10.) } else { format!("{value:.1}") }
}

calls! {
    now {
        /// Commands up to the next answer needed from the browser.
        pub fn driver_plan(request:DriverRequest,phase:DriverPhase,reply:&str)->DriverPlan{
            let mut out=DriverPlan::new();
            if let Err(error)=out.run(&request,phase,&Json::read(reply).unwrap_or_default()){out.error=Some(error);}
            out
        }
    }
}
