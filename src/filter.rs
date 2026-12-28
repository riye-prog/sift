use crate::lattice::Grid;
use crate::loot::{BOOK, Haul};
use crate::rng::Rng;
use std::time::{Duration, Instant};

#[derive(Clone, Copy, PartialEq, Eq, Debug, serde::Serialize, serde::Deserialize)]
pub enum Start {
    Village = 0,
    Portal = 1,
    Shipwreck = 2,
    Temple = 3,
    Treasure = 4,
}

impl Start {
    pub const ALL: [Start; 5] = [Start::Village, Start::Portal, Start::Shipwreck, Start::Temple, Start::Treasure];

    pub fn label(&self) -> &'static str {
        ["village", "ruined portal", "shipwreck", "desert temple", "buried treasure"][*self as usize]
    }

    pub fn grid(&self) -> Option<Grid> {
        match self {
            Start::Village => Some(Grid { spacing: 32, span: 24, salt: 10387312 }),
            Start::Portal => Some(Grid { spacing: 40, span: 25, salt: 34222645 }),
            Start::Shipwreck => Some(Grid { spacing: 24, span: 20, salt: 165745295 }),
            Start::Temple => Some(Grid { spacing: 32, span: 24, salt: 14357617 }),
            Start::Treasure => None,
        }
    }
}

pub const NETHER: Grid = Grid { spacing: 27, span: 23, salt: 30084232 };
pub const BASTIONS: [&str; 4] = ["housing", "stables", "treasure", "bridge"];
pub const FARTHEST: i32 = 400;

#[derive(Clone, PartialEq, Debug, serde::Serialize, serde::Deserialize)]
pub struct Rule {
    pub start: Start,
    pub item: u8,
    pub enchant: Option<(u8, u8)>,
    pub count: i32,
}

impl Rule {
    pub fn met(&self, haul: &Haul) -> bool {
        haul.count(self.item, self.enchant) >= self.count
    }

    pub fn label(&self) -> String {
        let mut words = BOOK.item_label(self.item);
        if let Some((enchant, level)) = self.enchant {
            let or_better = if level < BOOK.top_level(enchant) { "+" } else { "" };
            words = format!("{words}, {}{or_better}", BOOK.magic_label(enchant, level));
        }
        if self.count > 1 { format!("{words} x{}", self.count) } else { words }
    }
}

const ENOUGH: u64 = 400;
const FEW: u64 = 20;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum LootOdds {
    About(u64),
    RarerThan(u64),
}

#[derive(Default, Clone, Copy, PartialEq, Eq, Debug, serde::Serialize, serde::Deserialize)]
pub enum Mode {
    #[default]
    Combined,
    Overworld,
    Nether,
    End,
    Rng,
}

impl Mode {
    pub fn overworld(self) -> bool {
        matches!(self, Self::Combined | Self::Overworld)
    }
    pub fn nether(self) -> bool {
        matches!(self, Self::Combined | Self::Nether)
    }
}

#[derive(Clone, PartialEq, Debug, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Filter {
    pub mode: Mode,
    pub end: crate::end::EndFilter,
    pub barter: crate::barter::Barter,
    pub entry: (i32, i32),
    pub starts: [bool; 5],
    pub start_distance: i32,
    pub smith: bool,
    pub portal_ready: bool,
    pub iron: i32,
    pub rules: Vec<Rule>,
    pub bastion_distance: i32,
    pub bastions: [bool; 4],
    pub fortress_distance: i32,
    pub no_deltas: bool,
}

impl Default for Filter {
    fn default() -> Self {
        Filter {
            mode: Mode::Combined,
            end: Default::default(),
            barter: Default::default(),
            entry: (0, 0),
            starts: [true; 5],
            start_distance: 96,
            smith: true,
            portal_ready: true,
            iron: 4,
            rules: Vec::new(),
            bastion_distance: 128,
            bastions: [true; 4],
            fortress_distance: 240,
            no_deltas: true,
        }
    }
}

impl Filter {
    pub fn check_end(&self) -> bool {
        self.mode == Mode::End || self.mode == Mode::Combined && self.end != Default::default()
    }

    pub fn active(&self) -> Self {
        let mut f = self.clone();
        if !f.mode.nether() {
            f.bastion_distance = 0;
            f.fortress_distance = 0;
            f.no_deltas = false;
        }
        if !f.mode.overworld() {
            f.starts = [false; 5];
            f.rules.clear();
        }
        if !f.check_end() {
            f.end = Default::default();
        }
        if f.mode != Mode::Rng {
            f.barter = Default::default();
        }
        if f.mode != Mode::Nether {
            f.entry = (0, 0);
        }
        f
    }

    pub fn problem(&self) -> Option<&'static str> {
        if self.mode == Mode::Rng && !self.barter.possible() {
            Some("Check item counts and gold budget")
        } else if self.check_end() && !self.end.spawns.contains(&true) {
            Some("Choose an End spawn")
        } else if self.check_end() && (!self.end.pillars.contains(&true) || !(self.end.front || self.end.back)) {
            Some("Choose a pillar and a side")
        } else if self.check_end() && self.end.upper_offset().is_none() {
            Some("Pick a diagonal RNG seed or unlink it")
        } else if self.check_end() && self.end.min_y as f32 + self.end.upper_offset().unwrap_or(25.) > self.end.flyaway_max as f32 {
            Some("Raise flyaway Y or lower minimum node Y")
        } else if self.check_end() && self.end.min_y > self.end.max_y {
            Some("Minimum node Y exceeds maximum")
        } else if self.mode.overworld() && !self.starts.contains(&true) {
            Some("Tick at least one kind of start")
        } else if self.mode.nether() && self.bastion_distance > 0 && !self.bastions.contains(&true) {
            Some("Tick at least one bastion type, or turn the bastion off")
        } else {
            None
        }
    }

    pub fn rules_for(&self, start: Start) -> impl Iterator<Item = &Rule> {
        self.rules.iter().filter(move |r| r.start == start)
    }

    pub fn accepts(&self, start: Start, haul: &Haul) -> bool {
        (start == Start::Portal || haul.iron() >= self.iron) && self.rules_for(start).all(|r| r.met(haul))
    }

    pub fn needs_smith(&self) -> bool {
        self.smith || self.iron > 0 || self.rules_for(Start::Village).next().is_some()
    }

    pub fn loot_odds(&self, start: Start, patience: Duration) -> LootOdds {
        let mut rng = Rng::new(start as u64);
        let (mut good, mut draws) = (0u64, 0u64);
        let began = Instant::now();
        while good < ENOUGH && (draws % 1024 != 0 || draws == 0 || began.elapsed() < patience) {
            let haul = Haul::draw(start, &mut rng);
            good += self.rules_for(start).all(|r| r.met(&haul)) as u64;
            draws += 1;
        }
        if good >= FEW { LootOdds::About(draws / good) } else { LootOdds::RarerThan(draws / FEW) }
    }

    pub fn any_bastion(&self) -> bool {
        self.bastions == [true; 4]
    }
}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Hit {
    pub mode: Mode,
    pub end: Option<crate::end::Setup>,
    pub trades: Option<(i32, [i32; 17])>,
    pub seed: i64,
    pub start: Start,
    pub spawn: (i32, i32),
    pub start_at: (i32, i32),
    pub start_distance: i32,
    pub bastion: Option<(u8, i32, i32, i32)>,
    pub fortress: Option<(i32, i32, i32)>,
    pub loot: String,
    pub chest: Vec<String>,
    pub score: i32,
}
