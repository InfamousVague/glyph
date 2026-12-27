//! Geometry and stable seats for the call. Flutter supplies the room, media shapes and speaking levels.
use crate::{calls, wire};
use std::cmp::Reverse;
use std::collections::HashSet;

const ASPECT: f64 = 4.0 / 3.0;
const TALL: f64 = 0.75;
const MINIMUM: CallBox = CallBox { width: 88.0, height: 66.0 };
const EMPTY: CallBox = CallBox { width: 0.0, height: 0.0 };

wire! {
    pub struct CallBox {
        pub width: f64,
        pub height: f64,
    }
    pub struct CallGrid {
        pub cols: u32,
        pub rows: u32,
        pub tile: CallBox,
        pub shown: u32,
        pub more: u32,
        pub face: f64,
    }
    pub struct CallRatios {
        pub widest: f64,
        pub tallest: f64,
    }
    pub struct CallStageLayout {
        pub side: bool,
        pub large: CallBox,
        pub strip: CallBox,
        pub tile: CallBox,
        pub lanes: u32,
    }
    pub struct CallFace {
        pub id: String,
        pub me: bool,
        pub music: bool,
        pub muted: bool,
        pub video: bool,
        pub level: f64,
        pub heard: Option<i64>,
    }
    pub struct ScreenCandidate {
        pub id: String,
        pub me: bool,
        pub screen: bool,
        pub muted: bool,
        pub order: i64,
        pub level: f64,
    }
    pub struct StageMember {
        pub listening: bool,
        pub hand: bool,
    }
    pub struct StageCounts {
        pub listening: u32,
        pub hands: u32,
    }
    pub struct CallRow {
        pub face: f64,
        pub shown: u32,
        pub more: u32,
    }
}

impl CallBox {
    fn area(&self) -> f64 {
        self.width * self.height
    }

    fn shape(&self, widest: f64, tallest: f64) -> Self {
        if self.width > self.height * widest {
            Self { width: self.height * widest, height: self.height }
        } else if self.width < self.height * tallest {
            Self { width: self.width, height: self.width / tallest }
        } else {
            self.clone()
        }
    }

    fn fits(&self, least: &Self) -> bool {
        self.width >= least.width - 1e-9 && self.height >= least.height - 1e-9
    }

    fn picture(&self, ratio: f64, least: &Self) -> Option<Self> {
        if !ratio.is_finite() || ratio <= 0.0 || self.width <= 0.0 || self.height <= 0.0 {
            return None;
        }
        let size = self.shape(ratio, ratio);
        size.fits(least).then_some(size)
    }

    fn divided(&self, cols: u32, rows: u32, gap: f64) -> Self {
        let split = |space: f64, n: u32| (space - gap * f64::from(n - 1)) / f64::from(n);
        Self { width: split(self.width, cols), height: split(self.height, rows) }
    }

    fn grid(&self, n: u32, gap: f64, least: &Self, widest: f64, tallest: f64) -> CallGrid {
        if n == 0 || self.width < least.width || self.height < least.height {
            return CallGrid::empty(n);
        }
        let cols = fit(self.width, least.width, gap);
        let rows = fit(self.height, least.height, gap);
        let capacity = cols.saturating_mul(rows);
        if capacity >= n {
            for (wide, tall) in [(widest, tallest), (widest.max(ASPECT), tallest.min(TALL))] {
                let mut best: Option<CallGrid> = None;
                for across in 1..=cols.min(n) {
                    let down = n.div_ceil(across);
                    let cell = self.divided(across, down, gap);
                    if cell.width < least.width || cell.height < least.height {
                        continue;
                    }
                    let tile = cell.shape(wide, tall);
                    if tile.fits(least) && best.as_ref().is_none_or(|it| tile.area() > it.tile.area() * 1.0001) {
                        best = Some(CallGrid { cols: across, rows: down, tile, shown: n, more: 0, face: 0.0 });
                    }
                }
                if let Some(it) = best {
                    return it;
                }
            }
        }
        if capacity < 2 {
            return CallGrid::empty(n);
        }
        let cell = self.divided(cols, rows, gap);
        let tile = cell.shape(widest, tallest);
        let shown = (capacity - 1).min(n);
        CallGrid { cols, rows, tile: if tile.fits(least) { tile } else { cell }, shown, more: n - shown, face: 0.0 }
    }
}

fn fit(space: f64, least: f64, gap: f64) -> u32 {
    ((space + gap) / (least + gap)).floor() as u32
}

impl CallGrid {
    fn empty(more: u32) -> Self {
        Self { cols: 0, rows: 0, tile: EMPTY, shown: 0, more, face: 0.0 }
    }

    fn filled(&self, shapes: &[f64], least: &CallBox) -> f64 {
        let other = (self.shown as usize).saturating_sub(shapes.len()) as f64 * self.tile.area();
        shapes.iter().filter_map(|&s| self.tile.picture(s, least)).fold(other, |sum, tile| sum + tile.area())
    }
}

fn ratios(shapes: &[f64]) -> Option<CallRatios> {
    let mut known = shapes.iter().copied().filter(|x| x.is_finite() && *x > 0.0).map(|x| x.clamp(9.0 / 16.0, 16.0 / 9.0));
    let first = known.next()?;
    Some(known.fold(CallRatios { widest: first, tallest: first }, |r, x| CallRatios { widest: r.widest.max(x), tallest: r.tallest.min(x) }))
}

/// Keep half a tile in view at the edge so the strip looks scrollable.
fn peek(extent: f64, least: f64, gap: f64) -> f64 {
    let whole = fit(extent, least, gap);
    let next = extent - f64::from(whole) * (least + gap);
    if (least * 0.3..=least * 0.8).contains(&next) {
        return least;
    }
    for k in (1..=whole).rev() {
        let k = f64::from(k);
        let size = (extent - k * gap) / (k + 0.5);
        if size >= least {
            return size;
        }
    }
    least
}

fn stage(room: CallBox, others: u32, gap: f64, aspect: f64, widest: f64) -> CallStageLayout {
    let CallBox { width: w, height: h } = room;
    if w < 200.0 || h < 150.0 {
        return CallStageLayout { side: false, large: EMPTY, strip: EMPTY, tile: EMPTY, lanes: 0 };
    }
    let many = others.max(1);
    let mut side_width = (w * 0.18).clamp(104.0, 184.0);
    let mut lanes = 1;
    let fits_down = ((h + gap) / f64::from(many) - gap) * ASPECT;
    if fits_down >= MINIMUM.width {
        side_width = side_width.min(fits_down);
    } else {
        let across = |width: f64| (((w - h * widest) / (width + gap)).floor() as u32).max(1);
        let down = fit(h, MINIMUM.height, gap).max(1);
        lanes = many.div_ceil(down).min(across(MINIMUM.width));
        side_width = MINIMUM.width;
        if lanes.saturating_mul(down) < many {
            side_width = peek(h, MINIMUM.height, gap) * ASPECT;
            lanes = across(side_width);
        }
    }
    let strip = f64::from(lanes) * side_width + f64::from(lanes - 1) * gap;
    let side = CallStageLayout {
        side: true,
        large: CallBox { width: w - strip - gap, height: h },
        strip: CallBox { width: strip, height: h },
        tile: CallBox { width: side_width, height: side_width / ASPECT },
        lanes,
    };
    let mut height = (h * 0.2).clamp(MINIMUM.height, 104.0);
    let fits_across = ((w + gap) / f64::from(many) - gap) / ASPECT;
    if fits_across < height {
        height = if fits_across >= MINIMUM.height { fits_across } else { peek(w, MINIMUM.width, gap) / ASPECT };
    }
    let under = CallStageLayout {
        side: false,
        large: CallBox { width: w, height: h - height - gap },
        strip: CallBox { width: w, height },
        tile: CallBox { width: height * ASPECT, height },
        lanes: 1,
    };
    let held = |box_: &CallBox| {
        let width = box_.width.min(box_.height * aspect).max(0.0);
        width * (width / aspect)
    };
    if held(&side.large) > held(&under.large) { side } else { under }
}

/// Fill holes before extending a strip, without moving the people who kept their seats.
fn seats<'a>(mut slots: Vec<Option<&'a str>>, order: impl Iterator<Item = &'a str>) -> Vec<String> {
    let had: HashSet<_> = slots.iter().flatten().copied().collect();
    let mut fresh = order.filter(|id| !had.contains(id));
    for slot in &mut slots {
        if slot.is_none() {
            *slot = fresh.next();
        }
    }
    slots.into_iter().flatten().chain(fresh).map(str::to_owned).collect()
}

calls! {
    now {
        /// Prefer a remote share, then a speaking camera, then the newest camera.
        /// Local pictures are the last choice. Return the original media slot to the host.
        pub fn screen_picture(items: Vec<ScreenCandidate>, talker: Option<&str>, screens_only: bool) -> Option<u32> {
            let visible=items.iter().enumerate().filter(|(_,p)|!screens_only || p.screen);
            let priority=|p:&ScreenCandidate| {
                if p.me { (3,Reverse(0)) }
                else if p.screen { (0,Reverse(p.order)) }
                else if talker==Some(p.id.as_str()) { (1,Reverse(0)) }
                else { (2,Reverse(p.order)) }
            };
            visible.min_by_key(|(_,p)|priority(p)).map(|(i,_)|i as u32)
        }
        pub fn screen_loudest(items: Vec<ScreenCandidate>, threshold: f64) -> Option<u32> {
            let mut best=threshold;
            let mut index=None;
            for (i,it) in items.into_iter().enumerate() {
                if !it.muted && it.level>best {
                    best=it.level;
                    index=Some(i as u32);
                }
            }
            index
        }
        pub fn screen_stage_count(members: Vec<StageMember>) -> StageCounts {
            StageCounts {
                listening:members.iter().filter(|p|p.listening).count() as u32,
                hands:members.iter().filter(|p|p.hand).count() as u32,
            }
        }
        pub fn screen_layout(room: CallBox, count: u32, video: bool, staged: bool, gap: f64) -> String {
            if staged { return "speaker".into(); }
            if video { return "grid".into(); }
            let grid = room.grid(count, gap, &MINIMUM, ASPECT, TALL);
            if grid.more > 0 || grid.tile.width < 110.0 { "faces".into() } else { "grid".into() }
        }
        pub fn screen_grid(room: CallBox, count: u32, gap: f64, least: CallBox, widest: f64, tallest: f64, shapes: Vec<f64>) -> CallGrid {
            let plain = room.grid(count, gap, &least, widest, tallest);
            let shapes: Vec<_> = shapes.into_iter().filter(|s| s.is_finite() && *s > 0.0).collect();
            let Some(range) = ratios(&shapes) else { return plain; };
            let pictured = room.grid(count, gap, &least, range.widest, range.tallest);
            if pictured.more > 0 || pictured.shown == 0 { return plain; }
            if plain.more > 0 || pictured.filled(&shapes, &least) >= plain.filled(&shapes, &least) * 0.9999 { pictured } else { plain }
        }
        pub fn screen_tile(cell: CallBox, ratio: f64, least: CallBox) -> Option<CallBox> {
            cell.picture(ratio, &least)
        }
        pub fn screen_ratios(shapes: Vec<f64>) -> Option<CallRatios> { ratios(&shapes) }
        pub fn screen_faces(room: CallBox, count: u32, gap_x: f64, gap_y: f64, least: f64, most: f64, name: f64) -> CallGrid {
            let cell = |face: f64| CallBox { width: face + 20.0, height: face + name };
            let across = |d| fit(room.width, cell(d).width, gap_x);
            let down = |d| fit(room.height, cell(d).height, gap_y);
            let (cols, rows) = (across(least), down(least));
            if count == 0 || cols.saturating_mul(rows) < count.min(2) { return CallGrid::empty(count); }
            let mut face = most;
            while face >= least && face.is_finite() {
                let cols = across(face);
                if cols.saturating_mul(down(face)) >= count {
                    let rows = count.div_ceil(cols);
                    return CallGrid { cols: count.div_ceil(rows), rows, tile: cell(face), face, shown: count, more: 0 };
                }
                face -= 1.0;
            }
            let shown = cols.saturating_mul(rows).saturating_sub(1).min(count);
            CallGrid { cols, rows, tile: cell(least), face: least, shown, more: count - shown }
        }
        pub fn screen_stage(room: CallBox, others: u32, gap: f64, aspect: f64, widest: f64) -> CallStageLayout {
            stage(room, others, gap, aspect, widest)
        }
        pub fn screen_peek(extent: f64, least: f64, gap: f64) -> f64 { peek(extent, least, gap) }
        pub fn screen_row(room: CallBox, count: u32, gap: f64, counter: f64) -> CallRow {
            let face = room.height.min(40.0);
            if count == 0 || face < 20.0 { return CallRow {face:0.0,shown:0,more:count}; }
            if fit(room.width, face, gap) >= count { return CallRow {face,shown:count,more:0}; }
            if room.width < counter { return CallRow {face:0.0,shown:0,more:count}; }
            let shown = (((room.width - counter) / (face + gap)).floor() as u32).min(count);
            CallRow { face, shown, more: count - shown }
        }
        pub fn screen_speaker(people: Vec<CallFace>, current: Option<&str>, elapsed: Option<i64>, hold: i64, threshold: f64) -> String {
            let mut others = people.iter().filter(|p| !p.me && !p.music).peekable();
            let Some(first) = others.peek().copied() else { return people.first().map_or_else(|| "me".into(), |p| p.id.clone()); };
            let mut best = threshold;
            let mut loud = None;
            let mut here = None;
            for p in others {
                if current == Some(p.id.as_str()) { here = Some(p); }
                if !p.muted && p.level > best { best = p.level; loud = Some(p); }
            }
            let keep = loud.is_none() || elapsed.is_some_and(|it| it < hold);
            here.filter(|_| keep).or(loud).unwrap_or(first).id.clone()
        }
        pub fn screen_seats(people: Vec<CallFace>, places: u32, before: Vec<String>) -> Vec<String> {
            let places = places as usize;
            if places >= people.len() { return people.into_iter().map(|p|p.id).collect(); }
            let mut ranked: Vec<_> = people.iter().collect();
            ranked.sort_by_key(|p| (!p.me, !p.video, Reverse(p.heard)));
            let keep: HashSet<_> = ranked.into_iter().take(places).map(|p|p.id.as_str()).collect();
            let mut slots: Vec<_> = before.iter().take(places).map(|id| keep.contains(id.as_str()).then_some(id.as_str())).collect();
            slots.resize(places, None);
            seats(slots, people.iter().map(|p|p.id.as_str()).filter(|id|keep.contains(id)))
        }
        pub fn screen_strip(before: Vec<String>, ids: Vec<String>, large: Option<&str>) -> Vec<String> {
            let want: Vec<_> = ids.iter().map(String::as_str).filter(|id|Some(*id)!=large).collect();
            let wanted: HashSet<_> = want.iter().copied().collect();
            let slots = before.iter().filter_map(|id| {
                if wanted.contains(id.as_str()) { Some(Some(id.as_str())) } else { (Some(id.as_str())==large).then_some(None) }
            }).collect();
            seats(slots, want.into_iter())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_counter_reserves_the_last_cell() {
        let room = CallBox { width: 184.0, height: 66.0 };
        let grid = room.grid(3, 8.0, &MINIMUM, ASPECT, TALL);
        assert_eq!((grid.shown, grid.more), (1, 2));
        assert_eq!(grid.tile, MINIMUM);
    }

    #[test]
    fn a_newcomer_takes_the_empty_seat() {
        assert_eq!(seats(vec![None, Some("b")], ["b", "c"].into_iter()), ["c", "b"]);
    }
}
