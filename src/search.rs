use crate::biome::{BIOMES, NO_VILLAGE, PortalKind, ShipKind, VILLAGES, is_spawnable};
use crate::chests::{Ship, temple, treasure};
use crate::filter::{BASTIONS, Filter, Hit, Mode, NETHER, Start};
use crate::lattice::{Grid, Walker};
use crate::layers::{Hunch, Rect, Scratch, Sisters, Wet};
use crate::loot::{BOOK, DIAMOND, FIRE_CHARGE, FLINT, FLINT_AND_STEEL, GOLD, GOLD_BLOCK, Haul, IRON, OBSIDIAN, TNT};
use crate::nether::NetherBiomes;
use crate::portal::{self, Placement, Portal};
use crate::rng::{ADD, MASK, MULT, Rng, region_offset, split_mix, step};
use crate::spawn::{AREA, SpawnPicks};
use crate::terrain::{Ground, Terrain};
use crate::village::Village;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicU32, AtomicU64, Ordering::Relaxed};
use std::time::{Duration, Instant};

pub const KEEP: usize = 40;
const REACH: i32 = 256;
const REGIONS: [(i32, i32); 4] = [(-1, -1), (0, -1), (-1, 0), (0, 0)];
const BATCH: usize = 1024;
const BATCHES: usize = 32;
const TRIES: u64 = 400;
const HUNCH: i32 = 32;
const LIKELY: f32 = 0.25;
const VILLAGE_TRIES: u32 = 3;
const MISSES: u32 = 2;
const ROUGH: i32 = 24;
const SHARE: f32 = 0.06;
const PASSES: u32 = 24;
const FLOOR: f32 = 1e-4;
const BALANCE: f32 = 0.05;
const HITS: u32 = 3;
const TREASURE_SALT: u64 = 10387320;
const TREASURE_LIMIT: u64 = 167773;
const TREASURE_REACH: i32 = REACH / 16;
const PORTAL_KINDS: [PortalKind; 4] = [PortalKind::Standard, PortalKind::Mountain, PortalKind::Jungle, PortalKind::Swamp];

#[repr(align(128))]
#[derive(Default)]
struct Counters {
    tested: AtomicU64,
    covered: AtomicU64,
    found: AtomicU64,
    passed: AtomicU64,
    matches: [AtomicU64; 5],
}

#[derive(Default, Clone, Copy)]
pub struct Tally {
    pub tested: u64,
    pub covered: u64,
    pub found: u64,
    pub passed: u64,
    pub matches: [u64; 5],
}

#[repr(align(128))]
pub struct Shared {
    pub filter: Filter,
    stop: AtomicBool,
    bars: [AtomicI32; 5],
    floors: [AtomicU32; 5],
    counters: Counters,
    fixed: bool,
    first_only: bool,
    lists: Mutex<[Vec<Hit>; 5]>,
}

impl Shared {
    pub fn new(filter: Filter) -> Self {
        Shared {
            filter: filter.active(),
            stop: AtomicBool::new(false),
            floors: std::array::from_fn(|_| AtomicU32::new(FLOOR.to_bits())),
            counters: Counters::default(),
            bars: std::array::from_fn(|_| AtomicI32::new(i32::MAX)),
            fixed: false,
            first_only: false,
            lists: Mutex::new(Default::default()),
        }
    }

    pub fn first_match(filter: Filter) -> Self {
        Self { first_only: true, ..Self::new(filter) }
    }

    pub fn with_bar(filter: Filter, bar: i32) -> Self {
        Shared { fixed: true, bars: std::array::from_fn(|_| AtomicI32::new(bar)), ..Self::new(filter) }
    }

    pub fn tally(&self) -> Tally {
        let c = &self.counters;
        Tally { tested: c.tested.load(Relaxed), covered: c.covered.load(Relaxed), found: c.found.load(Relaxed), passed: c.passed.load(Relaxed), matches: c.matches.each_ref().map(|n| n.load(Relaxed)) }
    }

    pub fn finish(&self) {
        self.stop.store(true, Relaxed);
    }

    fn add(&self, more: Tally, start: Start) {
        let c = &self.counters;
        c.tested.fetch_add(more.tested, Relaxed);
        c.covered.fetch_add(more.covered, Relaxed);
        c.found.fetch_add(more.found, Relaxed);
        c.passed.fetch_add(more.passed, Relaxed);
        if more.found > 0 {
            c.matches[start as usize].fetch_add(more.found, Relaxed);
        }
    }

    pub fn best(&self) -> Vec<Hit> {
        let mut all: Vec<Hit> = self.lists.lock().unwrap().iter().flatten().cloned().collect();
        all.sort_by_key(|h| (h.score, h.seed));
        all
    }

    fn bar(&self, start: Start) -> i32 {
        self.bars[start as usize].load(Relaxed)
    }

    pub fn restore(&self, hits: Vec<Hit>) {
        hits.into_iter().for_each(|hit| self.insert(hit));
    }

    fn insert(&self, hit: Hit) {
        let slot = hit.start as usize;
        let mut lists = self.lists.lock().unwrap();
        let list = &mut lists[slot];
        if list.iter().any(|h| h.seed as u64 & MASK == hit.seed as u64 & MASK) {
            return;
        }
        let at = list.partition_point(|h| h.score <= hit.score);
        list.insert(at, hit);
        if self.first_only {
            self.finish();
        }
        list.truncate(KEEP);
        if list.len() == KEEP && !self.fixed {
            self.bars[slot].store(list[KEEP - 1].score, Relaxed);
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Role {
    Bastion,
    Fortress,
    Start,
    Nothing,
}

#[derive(Clone, Copy)]
struct Cell {
    region: usize,
    x: i32,
    z: i32,
    least: i32,
}

struct Plan {
    start: Start,
    role: Role,
    grid: Grid,
    walker: Walker,
    cells: Vec<Cell>,
    spent: Duration,
    settling: Duration,
    floor: f32,
}

struct Test {
    grid: Grid,
    role: Role,
    offsets: Vec<u64>,
    table: Vec<u8>,
}

fn far(dx: i32, dz: i32) -> i32 {
    ((dx * dx + dz * dz) as f32).sqrt() as i32
}

fn beyond(value: i32, low: i32, high: i32) -> i32 {
    (low - value).max(value - high).max(0)
}

fn middle(chunk: i32) -> i32 {
    chunk * 16 + 8
}

fn reachable(chunk: i32) -> bool {
    middle(chunk).abs() <= REACH
}

fn nether_range(filter: &Filter, role: Role) -> i32 {
    if role == Role::Bastion { filter.bastion_distance } else { filter.fortress_distance }
}

impl Plan {
    fn new(filter: &Filter, start: Start) -> Self {
        let mut options = Vec::new();
        for role in [Role::Bastion, Role::Fortress] {
            let range = nether_range(filter, role);
            if range > 0 {
                let edge = REACH / 8;
                let cells = Self::cells(NETHER, |x, z| {
                    let least = far(beyond(middle(x), -edge, edge), beyond(middle(z), -edge, edge));
                    (least <= range).then_some(least)
                });
                let share = if role == Role::Bastion { 0.6 } else { 0.4 };
                options.push((cells.len() as f64 / (NETHER.span * NETHER.span) as f64 * share, role, NETHER, cells));
            }
        }
        if let Some(grid) = start.grid() {
            let cells = Self::cells(grid, |x, z| (reachable(x) && reachable(z)).then_some(0));
            options.push((cells.len() as f64 / (grid.span * grid.span) as f64, Role::Start, grid, cells));
        }
        let best = options.into_iter().min_by(|a, b| a.0.total_cmp(&b.0));
        let (_, role, grid, cells) = best.unwrap_or((0.0, Role::Nothing, NETHER, Vec::new()));
        Plan { start, role, grid, walker: Walker::new(grid.span), cells, spent: Duration::ZERO, settling: Duration::ZERO, floor: FLOOR }
    }

    fn cells(grid: Grid, least: impl Fn(i32, i32) -> Option<i32>) -> Vec<Cell> {
        let mut out = Vec::new();
        for (region, (rx, rz)) in REGIONS.iter().enumerate() {
            for x in 0..grid.span {
                for z in 0..grid.span {
                    if let Some(least) = least(rx * grid.spacing + x, rz * grid.spacing + z) {
                        out.push(Cell { region, x, z, least });
                    }
                }
            }
        }
        out.sort_by_key(|c| c.least);
        out
    }

    fn tests(&self, filter: &Filter, cell: Cell, bar: i32) -> Vec<Test> {
        let region = REGIONS[cell.region];
        let at = (middle(region.0 * self.grid.spacing + cell.x), middle(region.1 * self.grid.spacing + cell.z));
        let mut tests = Vec::new();
        for role in [Role::Bastion, Role::Fortress] {
            let range = nether_range(filter, role);
            if role == self.role || range <= 0 {
                continue;
            }
            let edge = REACH / 8;
            let (low, high) = match self.role {
                Role::Start => ((at.0 >> 3, at.1 >> 3), (at.0 >> 3, at.1 >> 3)),
                Role::Nothing => ((-edge, -edge), (edge, edge)),
                _ => {
                    let own = nether_range(filter, self.role).min(bar);
                    (((-edge).max(at.0 - own), (-edge).max(at.1 - own)), (edge.min(at.0 + own), edge.min(at.1 + own)))
                }
            };
            let limit = range.min(bar.saturating_sub(cell.least));
            tests.push(Test::new(NETHER, role, |x, z| far(beyond(middle(x), low.0, high.0), beyond(middle(z), low.1, high.1)) <= limit));
        }
        if let (Some(grid), true) = (self.start.grid(), self.role != Role::Start) {
            let limit = nether_range(filter, self.role).min(bar);
            tests.push(Test::new(grid, Role::Start, |x, z| reachable(x) && reachable(z) && far((middle(x) >> 3) - at.0, (middle(z) >> 3) - at.1) <= limit));
        }
        tests
    }
}

impl Test {
    fn new(grid: Grid, role: Role, good: impl Fn(i32, i32) -> bool) -> Self {
        let mut offsets = Vec::new();
        let mut table = Vec::new();
        for (rx, rz) in REGIONS {
            let from = table.len();
            for x in 0..grid.span {
                for z in 0..grid.span {
                    table.push(good(rx * grid.spacing + x, rz * grid.spacing + z) as u8);
                }
            }
            if table[from..].contains(&1) {
                offsets.push(grid.offset(rx, rz));
            } else {
                table.truncate(from);
            }
        }
        Test { grid, role, offsets, table }
    }

    fn keep(&self, seeds: &mut Vec<u64>) {
        match (self.grid.span, self.role) {
            (23, Role::Bastion) => self.sweep::<23>(seeds, |v| v >= 2),
            (23, _) => self.sweep::<23>(seeds, |v| v < 2),
            (20, _) => self.sweep::<20>(seeds, |_| true),
            (24, _) => self.sweep::<24>(seeds, |_| true),
            _ => self.sweep::<25>(seeds, |_| true),
        }
    }

    #[inline(always)]
    fn sweep<const SPAN: usize>(&self, seeds: &mut Vec<u64>, third: impl Fn(u64) -> bool) {
        let mut kept = 0;
        for i in 0..seeds.len() {
            let seed = seeds[i];
            let mut good = 0u8;
            for (offset, table) in self.offsets.iter().zip(self.table.chunks_exact(SPAN * SPAN)) {
                let first = step((seed.wrapping_add(*offset) & MASK) ^ MULT);
                let second = step(first);
                let x = (first >> 17) as u32 % SPAN as u32;
                let z = (second >> 17) as u32 % SPAN as u32;
                let last = (step(second) >> 17) as u32 % 5;
                good |= table[(x as usize) * SPAN + z as usize] & third(last as u64) as u8;
            }
            seeds[kept] = seed;
            kept += good as usize;
        }
        seeds.truncate(kept);
    }
}

struct Site {
    chunk: (i32, i32),
    haul: Haul,
    second: Haul,
    kinds: u8,
    odds: f32,
}

struct Route {
    bastion: Option<(u8, i32, i32, i32)>,
    fortress: Option<(i32, i32, i32)>,
    score: i32,
}

pub struct Worker<'a> {
    shared: &'a Shared,
    plans: Vec<Plan>,
    random: u64,
    scratch: Scratch,
    tally: Tally,
}

impl<'a> Worker<'a> {
    pub fn new(shared: &'a Shared, random: u64) -> Self {
        let plans = Start::ALL.iter().filter(|s| shared.filter.starts[**s as usize]).map(|s| Plan::new(&shared.filter, *s)).collect();
        Worker { shared, plans, random, scratch: Scratch::default(), tally: Tally::default() }
    }

    pub fn run(&mut self) {
        while !self.shared.stop.load(Relaxed) {
            self.unit();
        }
    }

    pub fn unit(&mut self) {
        if !self.shared.filter.mode.overworld() {
            self.independent();
            return;
        }
        let Some(index) = (0..self.plans.len()).min_by_key(|i| self.plans[*i].spent) else { return };
        let began = Instant::now();
        let mut plan = self.plans.swap_remove(index);
        let before = plan.settling;
        plan.floor = f32::from_bits(self.shared.floors[plan.start as usize].load(Relaxed));
        self.explore(&mut plan);
        self.shared.add(std::mem::take(&mut self.tally), plan.start);
        let spent = began.elapsed();
        let settling = (plan.settling - before).as_secs_f32();
        let tilt = (2.0 * settling - spent.as_secs_f32()) / BALANCE;
        let floor = &self.shared.floors[plan.start as usize];
        floor.store((f32::from_bits(floor.load(Relaxed)) * tilt.clamp(-0.5, 0.5).exp()).max(FLOOR).to_bits(), Relaxed);
        plan.spent += spent;
        self.plans.push(plan);
    }

    fn explore(&mut self, plan: &mut Plan) {
        let filter = &self.shared.filter;
        let bar = self.shared.bar(plan.start);
        let mut seeds: Vec<u64> = Vec::with_capacity(BATCH);
        let (mut passes, mut hits) = (0, 0);
        if plan.role == Role::Nothing {
            for _ in 0..BATCH {
                let seed = split_mix(&mut self.random) & MASK;
                self.count(1, 1);
                self.inspect(plan, seed, &mut passes, &mut hits);
                if self.shared.stop.load(Relaxed) || hits >= HITS {
                    return;
                }
            }
            return;
        }
        let usable = plan.cells.partition_point(|c| c.least < bar);
        if usable == 0 {
            std::thread::sleep(Duration::from_millis(5));
            return;
        }
        let cell = plan.cells[split_mix(&mut self.random) as usize % usable];
        let region = REGIONS[cell.region];
        let tests = plan.tests(filter, cell, bar);
        if tests.iter().any(|t| t.offsets.is_empty()) {
            return;
        }
        let offset = plan.grid.offset(region.0, region.1);
        let mut random = self.random;
        let mut walk = loop {
            let low = split_mix(&mut random);
            if let Some(walk) = plan.walker.start(cell.x, cell.z, low, offset, || split_mix(&mut random)) {
                break walk;
            }
        };
        self.random = random;
        let share = (plan.grid.span * plan.grid.span) as u64;
        for _ in 0..BATCHES {
            seeds.clear();
            let mut walked = 0;
            seeds.resize(BATCH, 0);
            let mut kept = 0;
            while walked < BATCH && !walk.done() {
                let first = walk.first_state();
                let last = (step(step(first)) >> 17) as u32 % 5;
                let good = match plan.role {
                    Role::Bastion => last >= 2,
                    Role::Fortress => last < 2,
                    _ => true,
                };
                seeds[kept] = walk.seed(first);
                kept += good as usize;
                walk.advance();
                walked += 1;
            }
            seeds.truncate(kept);
            for test in &tests {
                test.keep(&mut seeds);
            }
            self.count(walked as u64, walked as u64 * share / usable as u64);
            for seed in &seeds {
                self.inspect(plan, *seed, &mut passes, &mut hits);
                if self.shared.stop.load(Relaxed) || passes >= PASSES || hits >= HITS {
                    return;
                }
            }
            if walk.done() || self.shared.stop.load(Relaxed) {
                return;
            }
        }
    }

    fn count(&mut self, tested: u64, covered: u64) {
        self.tally.tested += tested;
        self.tally.covered += covered;
    }

    fn inspect(&mut self, plan: &mut Plan, seed: u64, passes: &mut u32, hits: &mut u32) {
        let start = plan.start;
        let filter = &self.shared.filter;
        if filter.check_end() && !filter.end.accepts_tower(seed) {
            return;
        }
        let mut sites = [(0i32, 0i32, false); 4];
        if filter.bastion_distance > 0 || filter.fortress_distance > 0 {
            for (site, (rx, rz)) in sites.iter_mut().zip(REGIONS) {
                let (x, z, state) = NETHER.chunk(seed, rx, rz);
                *site = (x, z, (step(state) >> 17) as u32 % 5 >= 2);
            }
        }
        let mut nether = None;
        let end = std::cell::OnceCell::new();
        let mut try_chunk = |worker: &mut Self, chunk: (i32, i32)| {
            if worker.shared.stop.load(Relaxed) {
                return;
            }
            let Some((route, site, picks)) = worker.route(start, seed, chunk, &sites, &mut nether, plan.floor) else { return };
            let setup = if filter.check_end() {
                let Some(setup) = *end.get_or_init(|| filter.end.check(seed)) else { return };
                Some(setup)
            } else {
                None
            };
            *passes += 1;
            worker.tally.passed += 1;
            let began = Instant::now();
            if let Some(mut hit) = worker.settle(start, seed, site, route, &picks) {
                hit.end = setup;
                *hits += 1;
                worker.tally.found += 1;
                worker.shared.insert(hit);
            }
            plan.settling += began.elapsed();
        };
        if let Some(grid) = start.grid() {
            for (rx, rz) in REGIONS {
                let (x, z, _) = grid.chunk(seed, rx, rz);
                if reachable(x) && reachable(z) {
                    try_chunk(self, (x, z));
                }
            }
            return;
        }
        for x in -TREASURE_REACH..TREASURE_REACH {
            for z in -TREASURE_REACH..TREASURE_REACH {
                let state = (seed.wrapping_add(region_offset(x, z, TREASURE_SALT)) & MASK) ^ MULT;
                if (state.wrapping_mul(MULT).wrapping_add(ADD) & MASK) >> 24 < TREASURE_LIMIT {
                    try_chunk(self, (x, z));
                }
            }
        }
    }

    fn route(&mut self, start: Start, seed: u64, chunk: (i32, i32), sites: &[(i32, i32, bool); 4], nether: &mut Option<NetherBiomes>, floor: f32) -> Option<(Route, Site, SpawnPicks)> {
        let filter = &self.shared.filter;
        let bar = self.shared.bar(start);
        let entry = (middle(chunk.0) >> 3, middle(chunk.1) >> 3);
        self.nether_route(seed, entry, sites, nether, bar, |score, nearest| {
            let range = filter.start_distance.min(bar.saturating_sub(score + nearest + 1));
            if range <= 0 || SpawnPicks::best_odds(range as f32) < floor {
                return None;
            }
            let site = self.site(start, seed, chunk)?;
            if SpawnPicks::best_odds(range as f32) * site.odds < floor {
                return None;
            }
            let picks = SpawnPicks::new(seed);
            if picks.odds(middle(chunk.1), range) * site.odds < floor {
                return None;
            }
            Some((site, picks))
        })
        .map(|(route, (site, picks))| (route, site, picks))
    }

    fn nether_route<T>(
        &self,
        seed: u64,
        entry: (i32, i32),
        sites: &[(i32, i32, bool)],
        nether: &mut Option<NetherBiomes>,
        bar: i32,
        before_biomes: impl FnOnce(i32, i32) -> Option<T>,
    ) -> Option<(Route, T)> {
        let filter = &self.shared.filter;
        let gap = |site: &(i32, i32, bool)| far(middle(site.0) - entry.0, middle(site.1) - entry.1);
        let mut score = 0;
        let mut fortress = None;
        if filter.fortress_distance > 0 {
            let best = sites.iter().filter(|s| !s.2).min_by_key(|s| gap(s))?;
            let distance = gap(best);
            if distance > filter.fortress_distance {
                return None;
            }
            score += distance;
            fortress = Some((middle(best.0), middle(best.1), distance));
        }
        let mut options: Vec<(i32, u8, (i32, i32))> = Vec::new();
        if filter.bastion_distance > 0 {
            for site in sites.iter().filter(|s| s.2) {
                let distance = gap(site);
                if distance <= filter.bastion_distance && score + distance < bar {
                    let kind = Rng::structure(seed, site.0, site.1).int(4) as u8;
                    if filter.bastions[kind as usize] {
                        options.push((distance, kind, (site.0, site.1)));
                    }
                }
            }
            if options.is_empty() {
                return None;
            }
            options.sort();
        }
        let checked = before_biomes(score, options.first().map_or(0, |o| o.0))?;
        let mut bastion = None;
        if filter.bastion_distance > 0 || filter.no_deltas {
            let nether = nether.get_or_insert_with(|| NetherBiomes::new(seed));
            if filter.no_deltas && nether.is_basalt(entry.0 >> 2, entry.1 >> 2) {
                return None;
            }
            if filter.bastion_distance > 0 {
                let best = options.iter().find(|o| !nether.is_basalt(o.2.0 * 4 + 2, o.2.1 * 4 + 2))?;
                bastion = Some((best.1, middle(best.2.0), middle(best.2.1), best.0));
                score += best.0;
            }
        }
        (score < bar).then_some((Route { bastion, fortress, score }, checked))
    }

    fn independent(&mut self) {
        let f = &self.shared.filter;
        let mut tally = Tally::default();
        for _ in 0..256 {
            if self.shared.stop.load(Relaxed) {
                break;
            }
            let seed = split_mix(&mut self.random);
            // Ranked treats zero as an unset dimension or RNG seed.
            if seed == 0 { continue; }
            tally.tested += 1;
            tally.covered += 1;
            // Standalone searches share one result bucket. No overworld start is tested.
            let mut h = Hit {
                mode: f.mode,
                seed: seed as i64,
                start: Start::Village,
                spawn: f.entry,
                start_at: (0, 0),
                start_distance: 0,
                bastion: None,
                fortress: None,
                end: None,
                trades: None,
                loot: String::new(),
                chest: vec![],
                score: 0,
            };
            match f.mode {
                Mode::End => {
                    let Some(setup) = f.end.check(seed) else { continue };
                    h.end = Some(setup);
                    h.score = setup.node;
                }
                Mode::Nether => {
                    let sites = REGIONS.map(|(rx, rz)| {
                        let (x, z, state) = NETHER.chunk(seed, rx, rz);
                        (x, z, (step(state) >> 17) as u32 % 5 >= 2)
                    });
                    let Some((route, ())) = self.nether_route(seed, f.entry, &sites, &mut None, self.shared.bar(h.start), |_, _| Some(())) else { continue };
                    h.bastion = route.bastion;
                    h.fortress = route.fortress;
                    h.score = route.score;
                }
                Mode::Rng => {
                    let totals = crate::barter::totals(seed, f.barter.gold);
                    if !f.barter.accepts(&totals) {
                        continue;
                    }
                    h.trades = Some((f.barter.gold, totals));
                    h.score = -totals.iter().enumerate().filter(|(i, _)| f.barter.counts[*i] > 0).map(|(_, n)| *n).sum::<i32>();
                }
                _ => unreachable!(),
            }
            tally.found += 1;
            self.shared.insert(h);
            break;
        }
        self.shared.add(tally, Start::Village);
    }

    fn site(&self, start: Start, seed: u64, chunk: (i32, i32)) -> Option<Site> {
        let filter = &self.shared.filter;
        let mut site = Site { chunk, haul: Haul::default(), second: Haul::default(), kinds: 0xFF, odds: 1.0 };
        match start {
            Start::Village => {}
            Start::Portal => {
                site.haul = portal::loot(seed, chunk.0, chunk.1);
                if !filter.accepts(start, &site.haul) {
                    return None;
                }
                if filter.portal_ready {
                    if !site.haul.has_lighter() {
                        return None;
                    }
                    site.kinds = 0;
                    site.odds = 0.0;
                    for (bit, kind) in PORTAL_KINDS.iter().enumerate() {
                        if *kind == PortalKind::Mountain {
                            site.kinds |= (site.kinds & 1) << bit;
                            continue;
                        }
                        let portal = Portal::new(seed, chunk.0, chunk.1, *kind);
                        let hidden = matches!(portal.placement, Placement::Underground | Placement::Mountain);
                        let share = if *kind == PortalKind::Swamp { 0.3 } else { 1.0 };
                        let odds = if hidden { 0.0 } else { portal.odds(&site.haul) * share };
                        if odds > 0.1 {
                            site.kinds |= 1 << bit;
                            site.odds = site.odds.max(odds);
                        }
                    }
                }
            }
            Start::Shipwreck => {
                site.haul = Ship::new(seed, chunk.0, chunk.1, false).loot(seed);
                site.second = Ship::new(seed, chunk.0, chunk.1, true).loot(seed);
                site.kinds = filter.accepts(start, &site.haul) as u8 | (filter.accepts(start, &site.second) as u8) << 1;
            }
            Start::Temple => {
                site.haul = temple(seed, chunk.0, chunk.1);
                site.kinds = filter.accepts(start, &site.haul) as u8;
            }
            Start::Treasure => {
                site.haul = treasure(seed, chunk.0, chunk.1);
                site.kinds = filter.accepts(start, &site.haul) as u8;
            }
        }
        (site.kinds != 0).then_some(site)
    }

    fn range(&self, start: Start, route: &Route) -> i32 {
        self.shared.filter.start_distance.min(self.shared.bar(start).saturating_sub(route.score + 1))
    }

    fn settle(&mut self, start: Start, seed: u64, mut site: Site, route: Route, picks: &SpawnPicks) -> Option<Hit> {
        let filter = &self.shared.filter;
        let (cx, cz) = site.chunk;
        let at = (middle(cx), middle(cz));
        let wants_smith = start == Start::Village && filter.needs_smith();
        if wants_smith {
            site.kinds = 0;
            for kind in (0..VILLAGES.len() as u8).filter(|k| VILLAGES[*k as usize] != "snowy") {
                if smith(filter, seed, site.chunk, kind, &mut Ground::flat()).is_some() {
                    site.kinds |= 1 << kind;
                }
            }
            if site.kinds == 0 {
                return None;
            }
        }
        let sisters = Sisters::new(seed, &[Rect::new(cx * 4 + 2, cz * 4 + 2, 1, 1), AREA]);
        let shape = sisters.shape_rect(1);
        let reach = self.range(start, &route) + HUNCH;
        let cell = |v: i32| (v >> 4).clamp(-16, 15);
        let window = (cell(at.0 - reach), cell(at.1 - reach), cell(at.0 + reach), cell(at.1 + reach));
        let hunch = Hunch::new(&sisters, 0, 1, Rect::new(window.0, window.1, window.2 - window.0 + 1, window.3 - window.1 + 1));
        let water = match start {
            Start::Shipwreck => Wet::Sea(sisters.source(0)),
            Start::Treasure => Wet::Coast(sisters.source(0)),
            _ => Wet::Any,
        };
        let (mut guesses, mut misses) = (0, 0);
        let mut terrain = None;
        let mut villages = [0u32; 5];
        let first = split_mix(&mut self.random);
        for turn in 0..0x10000 {
            if turn % 256 == 0 && self.shared.stop.load(Relaxed) {
                return None;
            }
            let high = first.wrapping_add(turn * 40503) & 0xFFFF;
            let look = hunch.look(high);
            if look.share < LIKELY || !(water != Wet::Any || allowed(filter, start, &site, look.point)) || picks.row(&look.rows).is_none_or(|row| (row - at.1).abs() > reach) {
                continue;
            }
            guesses += 1;
            if guesses > TRIES {
                break;
            }
            let range = self.range(start, &route);
            if !sisters.guess(high, water, &mut self.scratch) {
                continue;
            }
            sisters.land(0, high, &mut self.scratch);
            if !allowed(filter, start, &site, self.scratch.out[0]) {
                continue;
            }
            sisters.shape(1, high, &mut self.scratch);
            if picks.estimate(&self.scratch.mid, shape).is_none_or(|row| (row - at.1).abs() > range + ROUGH) || share_near(&self.scratch.mid, shape, at, range) < SHARE {
                continue;
            }
            let near = |scratch: &Scratch| {
                let chunk = picks.chunk(&scratch.out)?;
                let spawn = (chunk.0 * 16, chunk.1 * 16);
                let distance = far(at.0 - spawn.0, at.1 - spawn.1);
                (distance <= range).then_some((spawn, distance))
            };
            sisters.detail(1, &mut self.scratch);
            if near(&self.scratch).is_none() {
                continue;
            }
            sisters.begin(high, &mut self.scratch);
            sisters.land(0, high, &mut self.scratch);
            let id = self.scratch.out[0];
            if !allowed(filter, start, &site, id) {
                continue;
            }
            sisters.land(1, high, &mut self.scratch);
            let Some((corner, _)) = near(&self.scratch) else { continue };
            let biome = &BIOMES[id as usize];
            let world = high << 48 | seed;
            let chunk = (corner.0 >> 4, corner.1 >> 4);
            let terrain = terrain.get_or_insert_with(|| Terrain::new(seed));
            let rect = Rect::new(chunk.0 * 4 - 2, chunk.1 * 4 - 2, 9, 9);
            let Some(spawn) = Ground::new(terrain, &patch(world, rect), rect).spawn_block(chunk) else { continue };
            let distance = far(at.0 - spawn.0, at.1 - spawn.1);
            if distance > range {
                continue;
            }
            let (loot, chest) = match start {
                Start::Village if !wants_smith => (String::new(), Vec::new()),
                Start::Village => {
                    let tried = &mut villages[biome.village as usize];
                    *tried += 1;
                    if *tried == VILLAGE_TRIES {
                        site.kinds &= !(1 << biome.village);
                    }
                    let rect = Rect::new(cx * 4 - 32, cz * 4 - 32, 68, 68);
                    let biomes = patch(world, rect);
                    match smith(filter, seed, site.chunk, biome.village, &mut Ground::new(terrain, &biomes, rect)) {
                        Some(haul) => describe(filter, start, &haul),
                        None if site.kinds == 0 => return None,
                        None => continue,
                    }
                }
                Start::Portal => {
                    let mut words = describe(filter, start, &site.haul);
                    if filter.portal_ready {
                            let rect = Rect::new(cx * 4 - 10, cz * 4 - 10, 24, 24);
                        let biomes = patch(world, rect);
                        let portal = Portal::new(seed, cx, cz, biome.portal);
                        let mut ground = Ground::new(terrain, &biomes, rect);
                        let y = portal.height(&mut ground);
                        if y < portal::LOWEST || !portal.can_finish(&site.haul, y) || !portal.escapes_netherrack(&mut ground, y) {
                            misses += 1;
                            if misses == MISSES {
                                return None;
                            }
                            continue;
                        }
                        words.1.push(format!("Portal floor at height {y}"));
                    }
                    words
                }
                Start::Shipwreck if biome.ship == ShipKind::Beached => describe(filter, start, &site.second),
                _ => describe(filter, start, &site.haul),
            };
            return Some(Hit {
                mode: filter.mode,
                end: None,
                trades: None,
                seed: world as i64,
                start,
                spawn,
                start_at: at,
                start_distance: distance,
                bastion: route.bastion,
                fortress: route.fortress,
                loot,
                chest,
                score: route.score + distance,
            });
        }
        None
    }
}

fn share_near(shape: &[u8], rect: Rect, at: (i32, i32), range: i32) -> f32 {
    let cell = |v: i32| (v >> 4).clamp(-16, 15);
    let (left, right) = (cell(at.0 - range), cell(at.0 + range));
    let (mut near, mut all) = (0, 0);
    for z in cell(at.1 - range)..=cell(at.1 + range) {
        for x in -16..16 {
            let good = is_spawnable(shape[rect.index(x, z)]) as u32;
            all += good;
            near += good * (x >= left && x <= right) as u32;
        }
    }
    near as f32 / all.max(1) as f32
}

fn allowed(filter: &Filter, start: Start, site: &Site, id: u8) -> bool {
    let biome = &BIOMES[id as usize];
    match start {
        Start::Village => biome.village != NO_VILLAGE && site.kinds >> biome.village & 1 == 1,
        Start::Portal if filter.portal_ready => portal_bit(biome.portal).is_some_and(|bit| site.kinds >> bit & 1 == 1),
        Start::Portal => true,
        Start::Shipwreck => match biome.ship {
            ShipKind::Ocean => site.kinds & 1 != 0,
            ShipKind::Beached => site.kinds & 2 != 0,
            ShipKind::None => false,
        },
        Start::Temple => biome.temple,
        Start::Treasure => biome.treasure,
    }
}

fn smith(filter: &Filter, seed: u64, chunk: (i32, i32), kind: u8, ground: &mut Ground) -> Option<Haul> {
    let village = Village::grow(seed, chunk.0, chunk.1, kind, ground, true)?;
    let haul = village.smith_loot(seed).filter(|haul| filter.accepts(Start::Village, haul))?;
    if ground.is_flat() {
        return Some(haul);
    }
    Village::new(seed, chunk.0, chunk.1, kind, ground).and_then(|whole| whole.smith_loot(seed)).or(Some(haul))
}

fn portal_bit(kind: PortalKind) -> Option<usize> {
    PORTAL_KINDS.iter().position(|k| *k == kind)
}

pub fn patch(world: u64, rect: Rect) -> Vec<u8> {
    let mut scratch = Scratch::default();
    let sisters = Sisters::new(world & MASK, &[rect]);
    sisters.begin(world >> 48, &mut scratch);
    sisters.full(0, world >> 48, &mut scratch);
    scratch.out
}

fn describe(filter: &Filter, start: Start, haul: &Haul) -> (String, Vec<String>) {
    let mut parts = Vec::new();
    for rule in filter.rules_for(start) {
        let name = BOOK.item_label(rule.item).to_lowercase();
        match rule.enchant {
            Some((enchant, level)) => parts.extend(
                haul.gear().iter().filter(|g| g.item == rule.item && g.enchant == enchant && g.level >= level).map(|g| format!("{name} ({})", BOOK.magic_label(enchant, g.level))),
            ),
            None => parts.push(format!("{} {name}", haul.items[rule.item as usize])),
        }
    }
    let gold = haul.items[GOLD] as i32 + haul.items[GOLD_BLOCK] as i32 * 9;
    let usual = [
        (haul.iron(), "iron", IRON),
        (haul.items[DIAMOND] as i32, "diamond", DIAMOND),
        (haul.items[OBSIDIAN] as i32, "obsidian", OBSIDIAN),
        (gold, "gold", GOLD),
        (haul.items[FLINT_AND_STEEL] as i32, "flint and steel", FLINT_AND_STEEL),
        (haul.items[FIRE_CHARGE] as i32, "fire charge", FIRE_CHARGE),
        (haul.items[FLINT] as i32, "flint", FLINT),
        (haul.items[TNT] as i32, "tnt", TNT),
    ];
    for (count, name, item) in usual {
        if count > 0 && !filter.rules_for(start).any(|r| r.item as usize == item) {
            parts.push(format!("{count} {name}"));
        }
    }
    parts.dedup();
    (parts.join(", "), haul.contents())
}

impl Hit {
    pub fn line(&self) -> String {
        if let Some((gold, items)) = self.trades {
            return format!("{}\tRanked RNG\t{} gold\t{}", self.seed, gold, crate::barter::describe(&items).join(", "));
        }
        let setup = self.end.map(|e| match e.rng_seed {
            Some(seed) => format!("{}\tRanked RNG {seed}", e.summary()),
            None => e.summary(),
        });
        if self.mode == Mode::End {
            return format!("{}\tEnd\t{}", self.seed, setup.unwrap());
        }
        if self.mode == Mode::Nether {
            return format!(
                "{}\tNether\tentry {} {}\tbastion {}\tfortress {}",
                self.seed,
                self.spawn.0,
                self.spawn.1,
                self.bastion.map_or("-".into(), |b| format!("{} {} {} ({} away)", BASTIONS[b.0 as usize], b.1, b.2, b.3)),
                self.fortress.map_or("-".into(), |f| format!("{} {} ({} away)", f.0, f.1, f.2))
            );
        }
        format!(
            "{}\t{}\tspawn {} {}\tstart {} {} ({} away)\tbastion {}\tfortress {}\t{}",
            self.seed,
            self.start.label(),
            self.spawn.0,
            self.spawn.1,
            self.start_at.0,
            self.start_at.1,
            self.start_distance,
            self.bastion.map_or("-".into(), |b| format!("{} {} {} ({} away)", BASTIONS[b.0 as usize], b.1, b.2, b.3)),
            self.fortress.map_or("-".into(), |f| format!("{} {} ({} away)", f.0, f.1, f.2)),
            setup.map_or_else(|| self.loot.clone(), |e| format!("{}\t{}", self.loot, e))
        )
    }
}
