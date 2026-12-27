//! The Runestone resource pack hub. Only the named pictures may leave an archive.
//! The host opens the zip and draws the pixels. Re-check the choice after each
//! await: a late download can be kept but must never override a newer choice.
use crate::{calls, json, json::Json, names, text::units, wire};
use std::collections::HashSet;

const MIB: u32 = 1024 * 1024;
const SIDE: u32 = 1024;
const WINDOW: &str = "dialog/background";
const MIDDLE: &str = "button/middle";
const PANEL: &str = "resizeable_mode/side_panel_background";
const PAPER: &str = "chatbox/background";
const BAND: &str = "chatbox/buttons_background_stones";
const BUTTON: &str = "chatbox/button";
const WANTED: &[&str] = &[
    "chatbox/button",
    "chatbox/button_hovered",
    "chatbox/button_selected",
    "chatbox/button_new_messages",
    "chatbox/background",
    "chatbox/buttons_background_stones",
    "dialog/background",
    "dialog/background_brighter",
    "button/corner_top_left",
    "button/corner_top_right",
    "button/corner_bottom_left",
    "button/corner_bottom_right",
    "button/edge_top",
    "button/edge_bottom",
    "button/edge_left",
    "button/edge_right",
    "button/middle",
    "button/options_square",
    "other/window_close_button",
    "other/window_close_button_hovered",
    "resizeable_mode/side_panel_background",
    "resizeable_mode/tab_stone_middle",
    "other/minimap_orb_frame_small",
    "icon",
];

names! {
    pub enum ResourceJob { Watch, Read, Plain, Open, Fetch, Download, Draw, Select, Clear, Notify, Changed }
}

wire! {
    pub struct ResourceSample {
        pub name: String,
        pub mean: Option<u32>,
        pub darkest: Option<u32>,
        pub edge: u32,
    }
    pub struct ResourceColours {
        pub window: u32,
        pub panel: u32,
        pub parchment: u32,
        pub band: u32,
        pub button: u32,
        pub line: u32,
        pub edge: u32,
    }
    pub struct ResourceEntry {
        pub id: String,
        pub name: String,
        pub author: String,
        pub commit: String,
        pub tags: Vec<String>,
    }
    pub struct ResourceLimits {
        pub preference: String,
        pub usual: String,
        pub hub: String,
        pub status: u32,
        pub minimum_sprites: u32,
        pub wanted: Vec<String>,
        pub samples: Vec<String>,
        pub archive: u32,
        pub picture: u32,
        pub side: u32,
        pub manifest: u32,
        pub connect: u32,
        pub wait: u32,
    }
    pub struct ResourceFile {
        pub file: bool,
        pub name: String,
        pub size: i64,
    }
    pub struct ResourceSprite {
        pub index: u32,
        pub name: String,
    }
    pub struct ResourceState {
        pub pictures: bool,
        pub fetching: Option<String>,
        pub failed: Option<String>,
    }
    pub struct ResourceStep {
        pub state: ResourceState,
        pub action: String,
        pub jobs: Vec<ResourceJob>,
    }
    pub struct ResourcePair {
        pub archive: String,
        pub metadata: String,
    }
    pub struct ResourceMember {
        pub filename: String,
        pub archive: bool,
    }
    pub struct ResourceLinks {
        pub archive: String,
        pub page: String,
    }
}

impl ResourceEntry {
    fn read(j: &Json) -> Option<Self> {
        let field = |names: &[&str]| names.iter().filter_map(|name| j.get(name)).find(|v| !v.is_null()).map(Json::displayed);
        let id = field(&["internalName", "id"])?;
        let commit = field(&["commit"])?;
        if id.len() > 80
            || !id.as_bytes().first().is_some_and(u8::is_ascii_alphanumeric)
            || !id.bytes().all(|c| c.is_ascii_alphanumeric() || b"._-".contains(&c))
            || commit.len() != 40
            || !commit.bytes().all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
        {
            return None;
        }
        // A missing name uses the id as display text, subject to the limit.
        // An explicitly blank name falls back to the whole branch id.
        let display = field(&["displayName", "name"]);
        let name = units::trim(display.as_deref().unwrap_or(&id));
        let name = if name.is_empty() { id.clone() } else { units::start(name, 60) };
        let tags = match j.get("tags") {
            Some(Json::Null) | None => vec![],
            Some(list) => list.list()?.iter().map(Json::displayed).collect(),
        };
        let author = units::trim(&field(&["author"]).unwrap_or_default()).to_owned();
        Some(Self { id, name, author, commit, tags })
    }

    fn kept(self) -> Json {
        json!({"internalName":self.id,"displayName":self.name,"author":self.author,"commit":self.commit,"tags":self.tags})
    }
}

fn sorted(mut packs: Vec<ResourceEntry>) -> Vec<ResourceEntry> {
    packs.sort_by_cached_key(|it| it.name.to_lowercase().encode_utf16().collect::<Vec<_>>());
    packs
}

fn step(mut state: ResourceState, event: &str, here: bool, pictures: bool, chosen: &str, current: Option<&str>, id: &str) -> ResourceStep {
    use ResourceJob::*;
    // Publishing a change can wake the look listener immediately. Update the
    // selection before publishing and leave an automatic fetch unselected.
    let (action, jobs): (&str, &[ResourceJob]) = match event {
        "start" if here => {
            state.pictures = pictures;
            ("read", &[Watch, Read])
        }
        "look" => {
            let start = pictures && !state.pictures;
            state.pictures = pictures;
            if start { ("read", &[Read]) } else { ("", &[]) }
        }
        "use" if here => {
            state.failed = None;
            ("read", &[Select, Read])
        }
        "remove" if chosen == id => ("clear", &[Clear, Notify]),
        "remove" => ("", &[Notify]),
        "read" if Some(chosen) != current => {
            if chosen.is_empty() {
                ("plain", &[Plain, Notify, Changed])
            } else {
                ("open", &[Open])
            }
        }
        "missing" if chosen == id && pictures => ("fetch", &[Fetch]),
        "loaded" if chosen == id => ("draw", &[Draw, Notify, Changed]),
        "fetch" if here && !id.is_empty() && state.fetching.is_none() => {
            state.fetching = Some(id.to_owned());
            state.failed = None;
            ("download", &[Notify, Changed, Download])
        }
        "downloaded" => {
            state.fetching = None;
            if chosen == id { ("draw", &[Draw, Notify, Changed]) } else { ("", &[Notify, Changed]) }
        }
        "failed" => {
            state.fetching = None;
            state.failed = Some(id.into());
            ("", &[Notify, Changed])
        }
        "installed" => {
            state.failed = None;
            ("draw", &[Draw, Select, Notify])
        }
        _ => ("", &[]),
    };
    ResourceStep { state, action: action.into(), jobs: jobs.to_vec() }
}

const PARCHMENT: u32 = 0xffbebebe;

fn sample(name: &str, width: u32, height: u32, rgba: &[u8]) -> Option<ResourceSample> {
    if width == 0 || height == 0 || width > SIDE || height > SIDE || rgba.len() != (width * height * 4) as usize {
        return None;
    }
    let (width, height) = (width as usize, height as usize);
    let pixel = |x, y| {
        let start: usize = (y * width + x) * 4;
        &rgba[start..start + 4]
    };
    let colour = |r, g, b| u32::from_be_bytes([255, r, g, b]);
    // Only the central half, excluding the frame and translucent pixels.
    let (mut r, mut g, mut b, mut count) = (0u32, 0u32, 0u32, 0u32);
    for y in height / 4..height - height / 4 {
        for x in width / 4..width - width / 4 {
            let p = pixel(x, y);
            if p[3] >= 200 {
                r += u32::from(p[0]);
                g += u32::from(p[1]);
                b += u32::from(p[2]);
                count += 1;
            }
        }
    }
    let mean = (count != 0).then(|| colour((r / count) as u8, (g / count) as u8, (b / count) as u8));
    let row = |x| pixel(x, height / 2);
    let darkest = (0..width)
        .map(row)
        .filter(|p| p[3] >= 200)
        .min_by_key(|p| u32::from(p[0]) + u32::from(p[1]) + u32::from(p[2]))
        .map(|p| colour(p[0], p[1], p[2]));
    let [_, r, g, b] = mean.unwrap_or(PARCHMENT).to_be_bytes();
    let edge = (0..width / 4)
        .find(|&x| {
            let p = row(x);
            let off = u32::from(p[0].abs_diff(r)) + u32::from(p[1].abs_diff(g)) + u32::from(p[2].abs_diff(b));
            p[3] > 200 && off < 48
        })
        .map_or(6, |x| x.clamp(2, 12) as u32);
    Some(ResourceSample { name: name.into(), mean, darkest, edge })
}

calls! {
    now {
        /// Archive names are stable across hub updates. Metadata identifies
        /// which commit is currently paired with each local archive.
        pub fn resource_pair(id: &str) -> ResourcePair {
            ResourcePair { archive: format!("{id}.zip"), metadata: format!("{id}.json") }
        }
        /// Both installation and deletion change the archive first, then
        /// the metadata by which the local list discovers that archive.
        pub fn resource_changes(id: &str) -> Vec<ResourceMember> {
            let pair = resource_pair(id);
            vec![
                ResourceMember { filename: pair.archive, archive: true },
                ResourceMember { filename: pair.metadata, archive: false },
            ]
        }
        pub fn resource_links(id: &str, commit: &str) -> ResourceLinks {
            let base = "https://github.com/melkypie/resource-packs";
            ResourceLinks { archive: format!("{base}/archive/{commit}.zip"), page: format!("{base}/tree/{id}") }
        }
        pub fn resource_here(browser: bool, store: bool) -> bool {
            !browser && !store
        }
        pub fn resource_limits() -> ResourceLimits {
            ResourceLimits {
                preference: "resource_pack".into(),
                usual: "pack-duckscape".into(),
                hub: "https://raw.githubusercontent.com/melkypie/resource-packs/github-actions/manifest.js".into(),
                status: 200,
                minimum_sprites: 1,
                wanted: WANTED.iter().map(|s| s.to_string()).collect(),
                archive: 16 * MIB,
                picture: MIB,
                side: SIDE,
                samples: [WINDOW, MIDDLE, PANEL, PAPER, BAND, BUTTON].into_iter().map(str::to_owned).collect(),
                manifest: 4 * MIB,
                connect: 20,
                wait: 30,
            }
        }
        pub fn resource_sample(name: &str, width: u32, height: u32, rgba: &[u8]) -> Option<ResourceSample> {
            sample(name, width, height, rgba)
        }
        pub fn resource_colours(samples: Vec<ResourceSample>) -> ResourceColours {
            let find = |name: &str| samples.iter().find(|it| it.name == name);
            let mean = |name| find(name).and_then(|it| it.mean);
            let window = mean(WINDOW).or_else(|| mean(MIDDLE)).unwrap_or(0xff2e2e2e);
            ResourceColours {
                window, panel: mean(PANEL).unwrap_or(window), parchment: mean(PAPER).unwrap_or(PARCHMENT),
                band: mean(BAND).unwrap_or(window), button: mean(BUTTON).unwrap_or(window),
                line: find(BUTTON).and_then(|it| it.darkest).unwrap_or(0xff000000),
                edge: find(PAPER).map_or(6, |it| it.edge),
            }
        }
        pub fn resource_entry(raw: &str) -> Option<ResourceEntry> {
            ResourceEntry::read(&Json::read(raw)?)
        }
        pub fn resource_record(entry: ResourceEntry) -> String {
            entry.kept().to_string()
        }
        pub fn resource_hub(bytes: &[u8]) -> Option<Vec<ResourceEntry>> {
            let text = std::str::from_utf8(bytes).ok()?;
            let data = Json::read(text.strip_prefix('\u{feff}').unwrap_or(text))?;
            let mut packs = vec![];
            for item in data.list()? {
                if let Some(entry) = ResourceEntry::read(item) {
                    packs.push(entry);
                }
                // A valid record with non-list tags made the hub fail to load.
                else if item.get("tags").is_some_and(|t| !t.is_null() && t.list().is_none()) {
                    let mut test = item.clone().into_map();
                    test.remove("tags");
                    if ResourceEntry::read(&Json::Map(test)).is_some() {
                        return None;
                    }
                }
            }
            Some(sorted(packs))
        }
        pub fn resource_find(entries: Vec<ResourceEntry>, id: &str) -> Option<ResourceEntry> {
            entries.into_iter().rev().find(|e| e.id == id)
        }
        pub fn resource_metadata(paths: Vec<String>) -> Vec<u32> {
            paths.iter().enumerate().filter_map(|(i, p)| p.ends_with(".json").then_some(i as u32)).collect()
        }
        pub fn resource_installed(records: Vec<String>, archives: Vec<String>) -> Vec<ResourceEntry> {
            let present = archives.into_iter().collect::<HashSet<_>>();
            sorted(records.into_iter().filter_map(|raw| resource_entry(&raw)).filter(|entry| present.contains(&resource_pair(&entry.id).archive)).collect())
        }
        pub fn resource_sprites(files: Vec<ResourceFile>) -> Vec<ResourceSprite> {
            files
                .into_iter()
                .enumerate()
                .filter_map(|(index, file)| {
                    if !file.file || file.size > i64::from(MIB) {
                        return None;
                    }
                    let path = file.name.strip_suffix(".png")?;
                    let name = path.split_once('/').map_or(path, |(_, n)| n);
                    WANTED.contains(&name).then(|| ResourceSprite { index: index as u32, name: name.to_owned() })
                })
                .collect()
        }
        pub fn resource_step(state: ResourceState, event: &str, here: bool, pictures: bool, chosen: &str, current: Option<&str>, id: &str) -> ResourceStep {
            step(state, event, here, pictures, chosen, current, id)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn released_resource_defaults_and_acceptance() {
        let limits = resource_limits();
        assert_eq!(limits.preference, "resource_pack");
        assert_eq!(limits.usual, "pack-duckscape");
        assert_eq!(limits.hub, "https://raw.githubusercontent.com/melkypie/resource-packs/github-actions/manifest.js");
        assert_eq!((limits.archive, limits.picture, limits.side, limits.minimum_sprites), (16_777_216, 1_048_576, 1024, 1));
        assert_eq!(limits.status, 200);
    }

    #[test]
    fn a_blank_title_keeps_the_whole_branch_name_but_an_absent_title_is_shortened() {
        let id = "a".repeat(80);
        let commit = "e".repeat(40);
        let short = "a".repeat(60);
        let missing = json!({"id": id.as_str(), "commit": commit.as_str()});
        assert_eq!(ResourceEntry::read(&missing).unwrap().name, short);
        for title in ["", "  "] {
            let raw = json!({"id": id.as_str(), "commit": commit.as_str(), "name": title});
            assert_eq!(ResourceEntry::read(&raw).unwrap().name, id);
        }
    }

    #[test]
    fn archive_precedes_the_local_listing() {
        let data = Json::read(include_str!("../../vectors/plugin_remaining_v6.json")).unwrap();
        for row in data.get("writes").unwrap().list().unwrap() {
            let [id, expected] = row.list().unwrap() else { panic!() };
            let changes = resource_changes(id.str().unwrap());
            assert!(changes[0].archive && !changes[1].archive);
            assert_eq!(Json::from(changes.into_iter().map(|f| f.filename).collect::<Vec<_>>()), *expected);
        }
    }

    #[test]
    fn user_choices_and_downloads_publish_in_the_recorded_order() {
        let data = Json::read(include_str!("../../vectors/resource_steps_v6.json")).unwrap();
        for row in data.get("cases").unwrap().list().unwrap() {
            let [i, event, jobs] = row.list().unwrap() else { panic!() };
            let i = i.int().unwrap();
            let chosen = if i & 8 != 0 { "" } else { "pack-1" };
            let id = if i & 4 != 0 { chosen } else { "other" };
            let current = (i & 16 != 0).then_some(chosen);
            let busy = i & 32 != 0;
            let state = ResourceState { pictures: busy, fetching: busy.then(|| "busy".into()), failed: None };
            let result = resource_step(state, event.str().unwrap(), i & 1 != 0, i & 2 != 0, chosen, current, id);
            let expected = jobs.list().unwrap().iter().map(|job| ResourceJob::named(job.str().unwrap()).unwrap()).collect::<Vec<_>>();
            assert_eq!(result.jobs, expected, "{row}");
        }
        for row in data.get("targets").unwrap().list().unwrap() {
            let [id, hash, zip, record, archive, page] = row.list().unwrap() else { panic!() };
            let pair = resource_pair(id.str().unwrap());
            let links = resource_links(id.str().unwrap(), hash.str().unwrap());
            assert_eq!(pair.archive, zip.str().unwrap());
            assert_eq!(pair.metadata, record.str().unwrap());
            assert_eq!(links.archive, archive.str().unwrap());
            assert_eq!(links.page, page.str().unwrap());
        }
    }

    #[test]
    fn samples_replay_the_flutter_colour_and_edge_loops() {
        let fixture = Json::read(include_str!("../../vectors/resource_colours_v3.json")).unwrap();
        for (seed, expected) in fixture.list().unwrap().iter().enumerate() {
            let row = expected.list().unwrap();
            let w = row[0].int().unwrap() as usize;
            let h = row[1].int().unwrap() as usize;
            let mut rgba = vec![];
            for i in 0..w * h {
                for j in 0..3 {
                    let value = if seed < 10 {
                        ((seed * 193 + i * 13 + j * 29) % 255) as u8
                    } else if i % w >= seed - 9 {
                        110
                    } else {
                        0
                    };
                    rgba.push(value);
                }
                rgba.push(match seed {
                    0 => 199,
                    1..=9 => 199 + ((i + seed) % 3) as u8,
                    _ => 255,
                });
            }
            let got = resource_colours([PAPER, BUTTON].into_iter().map(|name| resource_sample(name, w as u32, h as u32, &rgba).unwrap()).collect());
            for (value, expect) in [got.window, got.button, got.parchment, got.line, got.edge].into_iter().zip(&row[2..]) {
                assert_eq!(Some(i64::from(value)), expect.int(), "seed {seed}");
            }
        }
        assert!(resource_sample(PAPER, 1, 1, &[]).is_none());
        assert!(resource_sample(PAPER, u32::MAX, 2, &[]).is_none());
    }

    #[test]
    fn entries_and_archive_members_match_dart() {
        let data = Json::read(include_str!("../../vectors/resource_pack_v1.json")).unwrap();
        for item in data.get("rows").unwrap().list().unwrap() {
            let [raw, want] = item.list().unwrap() else { panic!() };
            assert_eq!(resource_entry(&raw.to_string()).map(ResourceEntry::kept).unwrap_or_default(), *want);
        }
        let files = data
            .get("files")
            .unwrap()
            .list()
            .unwrap()
            .iter()
            .map(|file| {
                let [file, name, size] = file.list().unwrap() else { panic!() };
                ResourceFile { file: file.bool().unwrap(), name: name.str().unwrap().to_owned(), size: size.int().unwrap() }
            })
            .collect();
        let names = resource_sprites(files).into_iter().map(|file| Json::from(file.name)).collect();
        assert_eq!(Json::List(names), *data.get("sprites").unwrap());
    }

    #[test]
    fn only_a_complete_local_pair_counts() {
        let raw = |id: &str| json!({"id":id,"commit":"a".repeat(40)}).to_string();
        let got = resource_installed(vec![raw("a"), raw("Z"), raw("b")], vec!["Z.zip".into(), "b.zip".into()]);
        assert_eq!(got.iter().map(|e| &*e.id).collect::<Vec<_>>(), ["b", "Z"]);
        assert!(resource_hub(b"{}").is_none());
        assert!(resource_hub(&[0xff]).is_none());
    }

    #[test]
    fn stale_reads_and_late_downloads_do_not_change_the_look() {
        let state = ResourceState { pictures: true, fetching: None, failed: None };
        let take = |state, event, chosen| step(state, event, true, true, chosen, None, "x");
        assert_eq!(take(state.clone(), "loaded", "y").action, "");
        let got = take(state, "fetch", "x");
        assert_eq!(got.action, "download");
        assert_eq!(take(got.state.clone(), "fetch", "x").action, "");
        let next = take(got.state, "downloaded", "y");
        assert!(next.state.fetching.is_none() && next.action.is_empty());
        assert_eq!(take(next.state, "read", "").action, "plain");
    }
}
