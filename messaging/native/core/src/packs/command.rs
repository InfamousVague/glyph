//! The same check as the phone, for the author's command line.
use super::{
    format::{self, Asked, Does, Pack},
    names,
    parts::{FORMAT, Seen},
};
use crate::json::Json;

fn starter(template: &str, id: &str) -> Option<Vec<u8>> {
    let source = match template {
        "tool" => include_str!("templates/tool.json"),
        "sounds" => include_str!("templates/sounds.json"),
        "music" => include_str!("templates/music.json"),
        _ => return None,
    };
    let mut values = Json::read(source)?.into_map();
    values.set("id", id);
    Some(Json::Map(values).to_string().into_bytes())
}

fn migrate(pack: Pack) -> Vec<u8> {
    if pack.asks_for_all() || matches!(pack.does, Does::Core | Does::Effects(_)) {
        return pack.json.to_string().into_bytes();
    }
    let mut m = pack.json.into_map();
    m.set("format", FORMAT);
    match pack.does {
        Does::Texts(_) => {
            let mut permissions = vec!["sms.read"];
            permissions.extend(pack.permissions);
            m.set("permissions", permissions);
            let rules = m.remove("rules").unwrap_or_default();
            m.set("rules", crate::json!({"messages":rules}));
        }
        Does::Spaces(features) => {
            m.set("permissions", vec!["ui.spaces"]);
            m.set("rules", crate::json!({"spaces":crate::json!({"features":features})}));
        }
        _ => {}
    }
    Json::Map(m).to_string().into_bytes()
}

pub const LIMIT: usize = format::MOST;
/// Returns the file to write and the summary to print. Invalid input never has output bytes.
pub fn prepare(command: &str, input: &[u8], template: &str, app: &str, submission: bool) -> Result<(Vec<u8>, String), String> {
    if !app.is_empty() && names::version(app).is_none() {
        return Err("Expected an app version like 1.2.3".into());
    }
    let asked = Asked { app, to_send: submission };
    let source;
    let bytes = if command == "init" {
        source = starter(template, std::str::from_utf8(input).map_err(|_| "Expected a plugin ID")?).ok_or("Unknown template")?;
        &source[..]
    } else {
        input
    };
    let mut checked = format::read(bytes, asked);
    if command == "migrate"
        && let Some(pack) = checked.pack.take()
    {
        checked = format::read(&migrate(pack), asked);
    }
    let severity = if checked.pack.is_some() { "warning" } else { "error" };
    for issue in checked.issues {
        eprintln!("{severity} {} {}", issue.code, issue.path);
    }
    if checked.more > 0 {
        eprintln!("{severity} {} more", checked.more);
    }
    let (Some(pack), Some((canonical, digest))) = (checked.pack, checked.canonical) else { return Err("Plugin could not be built".into()) };
    let mut lines = vec![];
    if let Does::Effects(plan) = pack.does {
        for effect in plan.all {
            let op = match effect.seen {
                Seen::Particles { .. } => "particles",
                Seen::Shake { .. } => "shake",
            };
            lines.push(format!("  composer.typed -> window.content {op} {} ms", effect.lasts));
        }
    }
    lines.push(format!("{} {} · {} bytes · SHA-256 {digest}", pack.id, pack.version, canonical.len()));
    let output = match command {
        "init" | "migrate" => {
            let json: serde_json::Value = serde_json::from_slice(&canonical).map_err(|e| e.to_string())?;
            let mut file = serde_json::to_vec_pretty(&json).map_err(|e| e.to_string())?;
            file.push(b'\n');
            if file.len() > LIMIT {
                return Err("Formatted output exceeds 256 KiB".into());
            }
            file
        }
        "build" => canonical,
        "check" => vec![],
        _ => return Err("Unknown command".into()),
    };
    Ok((output, lines.join("\n")))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn kit_and_command_agree_on_every_signed_byte() {
        let vectors = Json::read(include_str!("../../vectors/plugin_author_v1.json")).unwrap();
        for v in vectors.list().unwrap() {
            let (source, _) = prepare("init", b"devstarter", v.get_str("template").unwrap(), "", false).unwrap();
            let (bytes, summary) = prepare("build", &source, "", "", false).unwrap();
            assert_eq!(bytes, v.get_str("bytes").unwrap().as_bytes());
            assert!(summary.ends_with(v.get_str("sha256").unwrap()));
            assert_eq!(prepare("migrate", &source, "", "", false).unwrap().0, source);
            assert!(prepare("check", &source, "", "", true).is_err());
        }
    }
}
