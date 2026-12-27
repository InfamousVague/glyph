//! What dresses a profile: at most one piece of each kind, said by its id and never as a picture. Which pieces there are, who
//! may wear one, and as what. How they look is the screens' to know.
use crate::json::{Json, Map};
use std::sync::LazyLock;

/// The kinds of piece, in the order they are written.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Kind {
    /// Around the picture.
    Decoration,
    /// Around the card, and behind its top.
    Frame,
    Banner,
    /// On the name, and over the whole card.
    Name,
    Effect,
    /// Behind the name.
    Nameplate,
}

impl Kind {
    pub const ALL: [Self; 6] = [Self::Decoration, Self::Frame, Self::Banner, Self::Name, Self::Effect, Self::Nameplate];

    /// What it is said under.
    pub fn key(self) -> &'static str {
        ["d", "fr", "bn", "ne", "pe", "np"][self as usize]
    }
}

/// The ids of what is worn, each empty where nothing of that kind is. A newer version's piece is kept, so that it is passed
/// on, and seen once this one knows it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Worn([String; 6]);

impl Worn {
    /// None for what is no map, as where nothing was said.
    pub fn read(from: &Json) -> Option<Self> {
        let all = from.map()?;
        let id = |kind: Kind| all.get(kind.key()).and_then(Json::str).filter(|it| is_id(it)).unwrap_or_default().into();
        Some(Self(Kind::ALL.map(id)))
    }

    pub fn of(&self, kind: Kind) -> &str {
        &self.0[kind as usize]
    }
    pub fn with(mut self, kind: Kind, id: &str) -> Self {
        self.0[kind as usize] = id.into();
        self
    }
    pub fn is_none(&self) -> bool {
        self.0.iter().all(String::is_empty)
    }

    pub fn to_json(&self) -> Json {
        let worn = Kind::ALL.into_iter().filter(|kind| !self.of(*kind).is_empty());
        Json::Map(Map(worn.map(|kind| (kind.key().into(), self.of(kind).into())).collect()))
    }
}

fn is_id(text: &str) -> bool {
    let fits = |c: u8| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-';
    (1..=40).contains(&text.len()) && text.bytes().all(fits) && !text.starts_with('-')
}

/// One thing whoever wears a piece chooses about it: its name, and its options, the first the one it starts with.
#[derive(Debug, PartialEq)]
pub struct Choice {
    pub key: &'static str,
    pub options: &'static [&'static str],
    /// The level of the piece it shows from.
    pub from: i64,
}

/// One piece there is.
#[derive(Debug, PartialEq)]
pub struct Piece {
    pub kind: Kind,
    pub id: &'static str,
    /// The pack it comes in, which is given to some people. Neither this nor a price: anyone may wear it.
    pub pack: Option<&'static str>,
    /// In Stardust. The relay charges by a list of its own.
    pub price: Option<i64>,
    /// What each level after the first costs.
    pub levels: &'static [i64],
    pub choices: &'static [Choice],
    /// Sold no more: worn by who has it, and shown to nobody else.
    pub is_retired: bool,
}

/// Both the built-in catalog and the artwork present on an individual device
/// use these same rules. Older devices can have only some of the pieces.
#[derive(Clone, Copy)]
pub(crate) struct Style<'a> {
    pub kind: &'a str,
    pub id: &'a str,
    pub pack: Option<&'a str>,
    pub price: Option<i64>,
    pub levels: &'a [i64],
    pub choices: bool,
    pub retired: bool,
}

impl Style<'_> {
    pub fn item(self) -> String {
        format!("{}:{}", self.kind, self.id)
    }
    pub fn item_of_level(self, level: i64) -> String {
        if level <= 1 { self.item() } else { format!("{}-{level}", self.item()) }
    }
    pub fn top_level(self) -> i64 {
        1 + self.levels.len() as i64
    }
    pub fn price_after(self, level: i64) -> Option<i64> {
        self.levels.get(usize::try_from(level.checked_sub(1)?).ok()?).copied()
    }
    pub fn is_open_to(self, held: &[String]) -> bool {
        self.pack.is_none_or(|pack| held.iter().any(|it| it == pack)) && (self.price.is_none() || held.contains(&self.item()))
    }
    pub fn sold(self) -> bool {
        self.price.is_some() && !self.retired
    }
    pub fn level_for(self, held: &[String]) -> i64 {
        if !self.is_open_to(held) {
            return 0;
        }
        (2..=self.top_level()).take_while(|level| held.contains(&self.item_of_level(*level))).last().unwrap_or(1)
    }
    pub fn worn_as(self, level: i64, picked: &[String]) -> String {
        if self.levels.is_empty() && !self.choices {
            return self.id.into();
        }
        let level = Some(level.to_string()).filter(|_| !self.levels.is_empty());
        [self.id.to_owned()].into_iter().chain(level).chain(picked.iter().cloned()).collect::<Vec<_>>().join("-")
    }
    pub fn is_worn_as(self, id: &str) -> bool {
        let has_more = !self.levels.is_empty() || self.choices;
        id.strip_prefix(self.id).is_some_and(|rest| rest.is_empty() || has_more && rest.starts_with('-'))
    }
}

impl Piece {
    pub(crate) fn style(&self) -> Style<'_> {
        Style {
            kind: self.kind.key(),
            id: self.id,
            pack: self.pack,
            price: self.price,
            levels: self.levels,
            choices: !self.choices.is_empty(),
            retired: self.is_retired,
        }
    }
    pub fn item(&self) -> String {
        self.style().item()
    }
    pub fn item_of_level(&self, level: i64) -> String {
        self.style().item_of_level(level)
    }
    pub fn top_level(&self) -> i64 {
        self.style().top_level()
    }
    pub fn price_after(&self, level: i64) -> Option<i64> {
        self.style().price_after(level)
    }
    pub fn is_open_to(&self, held: &[String]) -> bool {
        self.style().is_open_to(held)
    }
    pub fn level_for(&self, held: &[String]) -> i64 {
        self.style().level_for(held)
    }
    pub fn worn_as(&self, level: i64, picked: &[String]) -> String {
        self.style().worn_as(level, picked)
    }
    pub fn shown_as(&self) -> String {
        self.worn_as(self.top_level(), &self.choices.iter().map(|it| it.options[0].to_owned()).collect::<Vec<_>>())
    }
    fn is_worn_as(&self, id: &str) -> bool {
        self.style().is_worn_as(id)
    }
}

/// Pack gifts and purchases first, then free pieces, then anything else
/// available for purchase. A retired piece is visible only to its owner.
pub(crate) fn order<'a, T>(pieces: impl Iterator<Item = (T, Style<'a>)>, held: &[String], closed: bool) -> Vec<T> {
    let (mut mine, mut free, mut locked) = (vec![], vec![], vec![]);
    for (value, style) in pieces {
        if style.is_open_to(held) {
            if style.pack.is_some() || style.price.is_some() { mine.push(value) } else { free.push(value) }
        } else if closed && !style.retired {
            locked.push(value);
        }
    }
    mine.append(&mut free);
    mine.append(&mut locked);
    mine
}

pub(crate) fn catalog() -> impl Iterator<Item = &'static Piece> {
    CATALOG.iter()
}

pub fn offered(kind: Kind, held: &[String]) -> Vec<&'static Piece> {
    order(catalog().filter(|it| it.kind == kind).map(|it| (it, it.style())), held, false)
}

pub fn listed(kind: Kind, held: &[String]) -> Vec<&'static Piece> {
    order(catalog().filter(|it| it.kind == kind).map(|it| (it, it.style())), held, true)
}

pub fn sold() -> impl Iterator<Item = &'static Piece> {
    catalog().filter(|it| it.style().sold())
}

/// Those with something to choose about them.
pub(super) fn chosen_about() -> impl Iterator<Item = &'static Piece> {
    CATALOG.iter().filter(|it| !it.choices.is_empty())
}

/// The piece an id worn is of. None for a newer version's.
pub fn find(kind: Kind, id: &str) -> Option<&'static Piece> {
    let all = || CATALOG.iter().filter(|it| it.kind == kind);
    all().find(|it| it.id == id).or_else(|| all().find(|it| it.is_worn_as(id)))
}

const WINGS: Choice = Choice { key: "wings", options: &["prismatic", "moonfae"], from: 3 };
const PLATE: [Choice; 2] = [WINGS, Choice { key: "frame", options: &["uplink", "filigree"], from: 1 }];
const GALAXY: [i64; 4] = [1000, 2000, 3000, 5000];
const ORBIT: [i64; 4] = [500, 1000, 1500, 2500];

static CATALOG: LazyLock<Vec<Piece>> = LazyLock::new(|| {
    use Kind::*;
    let all = |kind, ids: &'static str, price| {
        let one = move |id| Piece { kind, id, pack: None, price, levels: &[], choices: &[], is_retired: false };
        ids.split_whitespace().map(one)
    };
    let alpha = |kind, id| all(kind, id, None).map(|it| Piece { pack: Some("alpha"), ..it });
    let levelled = |kind, id, price, levels| all(kind, id, Some(price)).map(move |it| Piece { levels, choices: &[WINGS], ..it });
    let sets = [Decoration, Nameplate, Frame].into_iter().flat_map(|kind| all(kind, "crystal-valley", Some(1000)));
    (alpha(Decoration, "space-station").chain(alpha(Frame, "space-station")).chain(alpha(Name, "ion-thruster")))
        .chain(all(Name, NAMES, Some(500)))
        .chain(all(Decoration, DECORATIONS, Some(500)))
        .chain(all(Effect, EFFECTS, Some(500)))
        .chain(levelled(Nameplate, "galaxy", 5000, &GALAXY).map(|it| Piece { choices: &PLATE, ..it }))
        .chain(levelled(Decoration, "lotus", 5000, &GALAXY))
        .chain(levelled(Decoration, "orbit", 2500, &ORBIT))
        .chain(levelled(Nameplate, "orbit", 2500, &ORBIT))
        .chain(levelled(Frame, "star-spine", 5000, &GALAXY))
        .chain(sets)
        .chain(all(Nameplate, OLD_PLATES, Some(500)).map(|it| Piece { is_retired: true, ..it }))
        .chain(all(Nameplate, "brackets squiggle", Some(500)))
        .chain(all(Banner, BANNERS, None))
        .chain(all(Name, FREE_NAMES, None))
        .collect()
});

const NAMES: &str = "prism embers nebula quantum ghost-trail gold-drip kaleidoscope holo-card shadow-clones spotlight hearts shards \
    blue-flame god-rays rainbow-flame one-bit chroma-pulse moonlight sakura crystal velvet scanner demo-plasma";
const DECORATIONS: &str = "aurora-ring fire-crown galaxy-swirl glitch corona saturn nebula-ring diamond-ring";
const EFFECTS: &str = "aurora nebula thunderstorm god-rays meteor-shower ink-drift solar-wind fireworks love";
const OLD_PLATES: &str = "uplink rocket crown flame ghost heart bolt moon sakura gem controller planet ufo mushroom wave skull note \
    coffee satellite terminal rank-bronze rank-silver rank-gold rank-diamond rank-master neon-fin racer tidepool campfire medic \
    sweetheart voltage reaper moonlit superstar evergreen carbon encore afterburner mainframe ink snowdrift sunset-strip vaporwave \
    laurel arcade party-time thunderhead magma permafrost canopy chrome bullion starfield candy-stripe stealth northern-lights \
    blood-moon hanami overclock";
const BANNERS: &str = "midnight-fog dialup-dusk lamplight-street phosphor-grid aurora paper-ghosts deep-space sunset-dunes city-rain \
    forest-mist";
const FREE_NAMES: &str = "flame galaxy gold-leaf ice holographic toxic sunrise ocean shimmer spectral-glow rainbow";
