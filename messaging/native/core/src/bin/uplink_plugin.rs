//! Builds a checked .uplinkplugin using the core the desktop and phone use.
use std::{
    env,
    fs::{self, File, OpenOptions},
    io::{Read, Write},
    path::Path,
    process::ExitCode,
};
use uplink_core::plugin_command::{LIMIT, prepare};
const USAGE: &str = "uplink_plugin init ID OUT [--template=tool|sounds|music]
              check FILE [--submission]
              build FILE OUT [--submission]
              migrate FILE OUT
Add --app-version=X.Y.Z to check compatibility. Use --force to replace OUT.";

fn main() -> ExitCode {
    let args = env::args().skip(1).collect::<Vec<_>>();
    if args == ["--help"] {
        println!("{USAGE}");
        return ExitCode::SUCCESS;
    }
    match run(&args) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("{e}");
            ExitCode::from(if e == USAGE { 64 } else { 1 })
        }
    }
}
fn run(args: &[String]) -> Result<(), String> {
    let (mut submission, mut force, mut app, mut template) = (false, false, "", None);
    let mut words = vec![];
    for arg in args {
        match arg.as_str() {
            "--submission" => submission = true,
            "--force" => force = true,
            s if s.starts_with("--app-version=") => app = &s["--app-version=".len()..],
            s if s.starts_with("--template=") => template = Some(&s["--template=".len()..]),
            s if s.starts_with("--") => return Err(USAGE.into()),
            s => words.push(s),
        }
    }
    let (command, input, out) = match words.as_slice() {
        ["check", src] => ("check", *src, None),
        [cmd @ ("init" | "migrate" | "build"), src, out] => (*cmd, *src, Some(*out)),
        _ => return Err(USAGE.into()),
    };
    if template.is_some() && command != "init" {
        return Err(USAGE.into());
    }
    let io = |e: std::io::Error| e.to_string();
    let mut source = Vec::new();
    if command == "init" {
        source.extend_from_slice(input.as_bytes())
    } else {
        File::open(input).map_err(io)?.take((LIMIT + 1) as u64).read_to_end(&mut source).map_err(io)?;
    }
    let (bytes, summary) = prepare(command, &source, template.unwrap_or("tool"), app, submission)?;
    if let Some(out) = out {
        if command == "build" && !out.ends_with(".uplinkplugin") {
            return Err("Build output must end in .uplinkplugin".into());
        }
        if command != "init" && Path::new(out).exists() && fs::canonicalize(input).map_err(io)? == fs::canonicalize(out).map_err(io)? {
            return Err("Choose an output file different from the source".into());
        }
        // Replacing through a new file also leaves a source held by a second hard link untouched.
        if force && Path::new(out).exists() {
            let tmp = format!("{out}.{}.tmp", std::process::id());
            let mut file = File::create_new(&tmp).map_err(io)?;
            if let Err(err) = file.write_all(&bytes).and_then(|()| fs::rename(&tmp, out)) {
                let _ = fs::remove_file(&tmp);
                return Err(err.to_string());
            }
        } else {
            OpenOptions::new().write(true).create_new(true).open(out).map_err(io)?.write_all(&bytes).map_err(io)?;
        }
    }
    println!("{summary}");
    Ok(())
}
