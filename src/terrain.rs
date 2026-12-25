use crate::biome::BIOMES;
use crate::layers::Rect;
use crate::noise::{Perlin, lerp3, wrap};
use crate::rng::Rng;
use std::collections::HashMap;
use std::sync::LazyLock;

const LEVELS: usize = 33;
const SCALE: f64 = 684.412 * 0.9999999814507745;
const SEA: i32 = 63;
const FLAT: i32 = 68;

static WEIGHTS: LazyLock<[f32; 25]> = LazyLock::new(|| {
    std::array::from_fn(|i| {
        let (x, z) = (i as i32 % 5 - 2, i as i32 / 5 - 2);
        10.0f32 / ((x * x + z * z) as f32 + 0.2f32).sqrt()
    })
});

pub struct Terrain {
    low: Vec<Perlin>,
    high: Vec<Perlin>,
    main: Vec<Perlin>,
    depth: Vec<Perlin>,
}

struct Column {
    x: i32,
    z: i32,
    base: f64,
    stretch: f64,
    shift: f64,
    values: [f64; LEVELS],
}

impl Terrain {
    pub fn new(seed: u64) -> Self {
        Self::build(seed, true)
    }

    pub(crate) fn build(seed: u64, overworld: bool) -> Self {
        let mut rng = Rng::new(seed);
        let mut set = |count: usize, skip: u32| {
            rng.skip(skip);
            (0..count).map(|_| Perlin::new(&mut rng)).collect::<Vec<_>>()
        };
        Terrain { low: set(16, 0), high: set(16, 0), main: set(8, 0), depth: if overworld { set(16, 262 * 4 + 2620) } else { Vec::new() } }
    }

    fn density(&self, x: i32, y: i32, z: i32) -> f64 {
        self.scaled_density(x, y, z, SCALE, SCALE)
    }

    pub(crate) fn scaled_density(&self, x: i32, y: i32, z: i32, horizontal: f64, vertical: f64) -> f64 {
        let (x, y, z) = (x as f64, y as f64, z as f64);
        let narrow = horizontal / 80.0;
        let tall = vertical / 160.0;
        let mut blend = 0.0;
        let mut n = 1.0;
        for noise in &self.main {
            blend += noise.sample(wrap(x * narrow * n), wrap(y * tall * n), wrap(z * narrow * n), tall * n, y * tall * n) / n;
            n /= 2.0;
        }
        let t = (blend / 10.0 + 1.0) / 2.0;
        let sum = |set: &[Perlin]| {
            let mut total = 0.0;
            let mut n = 1.0;
            for noise in set {
                let step = vertical * n;
                total += noise.sample(wrap(x * horizontal * n), wrap(y * vertical * n), wrap(z * horizontal * n), step, y * step) / n;
                n /= 2.0;
            }
            total / 512.0
        };
        if t < 0.0 {
            sum(&self.low)
        } else if t > 1.0 {
            sum(&self.high)
        } else {
            let low = sum(&self.low);
            low + t * (sum(&self.high) - low)
        }
    }

    fn wobble(&self, x: i32, z: i32) -> f64 {
        let mut total = 0.0;
        let mut frequency = 1.0;
        let mut weight = 1.0 / 65535.0;
        for noise in &self.depth {
            total += noise.sample(wrap((x * 200) as f64 * frequency), -noise.y, wrap((z * 200) as f64 * frequency), frequency, 0.0) * weight;
            frequency /= 2.0;
            weight *= 2.0;
        }
        let value = if total < 0.0 { -total * 0.3 } else { total } * 24.575625 - 2.0;
        if value < 0.0 { value * 0.009486607142857142 } else { value.min(1.0) * 0.006640625 }
    }
}

pub struct Ground<'a> {
    terrain: Option<&'a Terrain>,
    biomes: &'a [u8],
    rect: Rect,
    columns: Vec<Column>,
    lookup: HashMap<(i32, i32), usize>,
}

impl Column {
    fn slope(&self, level: usize) -> f64 {
        let value = (1.0 - level as f64 * 2.0 / 32.0 + self.shift - 0.46875 + self.base) * self.stretch;
        if value > 0.0 { value * 4.0 } else { value }
    }

    fn empty(&self, level: usize) -> bool {
        self.slope(level) < -128.0
    }

    fn value(&mut self, terrain: &Terrain, level: usize) -> f64 {
        if self.values[level].is_nan() {
            let mut value = terrain.density(self.x, level as i32, self.z) + self.slope(level);
            let t = (32.0 - level as f64) / 3.0;
            if t <= 1.0 {
                value = -10.0 + t * (value + 10.0);
            }
            self.values[level] = value;
        }
        self.values[level]
    }
}

impl<'a> Ground<'a> {
    pub fn new(terrain: &'a Terrain, biomes: &'a [u8], rect: Rect) -> Self {
        Ground { terrain: Some(terrain), biomes, rect, columns: Vec::new(), lookup: HashMap::new() }
    }

    pub fn flat() -> Self {
        Ground { terrain: None, biomes: &[], rect: Rect::new(0, 0, 0, 0), columns: Vec::new(), lookup: HashMap::new() }
    }

    pub fn is_flat(&self) -> bool {
        self.terrain.is_none()
    }

    pub fn covers(&self, x: i32, z: i32) -> bool {
        if self.terrain.is_none() {
            return true;
        }
        let (x, z) = (x >> 2, z >> 2);
        self.rect.contains(x - 2, z - 2) && self.rect.contains(x + 3, z + 3)
    }

    pub fn biome(&self, x: i32, z: i32) -> u8 {
        self.biomes[self.rect.index(x >> 2, z >> 2)]
    }

    fn column(&mut self, x: i32, z: i32) -> usize {
        if let Some(found) = self.lookup.get(&(x, z)) {
            return *found;
        }
        let all = &*BIOMES;
        let middle = all[self.biomes[self.rect.index(x, z)] as usize].depth;
        let (mut scale, mut depth, mut weight) = (0.0f32, 0.0f32, 0.0f32);
        for dx in -2..=2 {
            for dz in -2..=2 {
                let biome = &all[self.biomes[self.rect.index(x + dx, z + dz)] as usize];
                let share = if biome.depth > middle { 0.5f32 } else { 1.0 };
                let w = share * WEIGHTS[(dx + 2 + (dz + 2) * 5) as usize] / (biome.depth + 2.0);
                scale += biome.scale * w;
                depth += biome.depth * w;
                weight += w;
            }
        }
        let base = (depth / weight * 0.5f32 - 0.125f32) as f64 * 0.265625;
        let stretch = 96.0 / (scale / weight * 0.9f32 + 0.1f32) as f64;
        let shift = self.terrain.map_or(0.0, |t| t.wobble(x, z));
        self.columns.push(Column { x, z, base, stretch, shift, values: [f64::NAN; LEVELS] });
        self.lookup.insert((x, z), self.columns.len() - 1);
        self.columns.len() - 1
    }

    fn corners(&mut self, x: i32, z: i32) -> [usize; 4] {
        let (qx, qz) = (x >> 2, z >> 2);
        [self.column(qx, qz), self.column(qx, qz + 1), self.column(qx + 1, qz), self.column(qx + 1, qz + 1)]
    }

    fn top_solid(&mut self, x: i32, z: i32, floor: i32) -> Option<i32> {
        let c = self.corners(x, z);
        let (tx, tz) = ((x & 3) as f64 / 4.0, (z & 3) as f64 / 4.0);
        for cell in ((floor >> 3)..32).rev() {
            let cell = cell as usize;
            if c.iter().all(|i| self.columns[*i].empty(cell) && self.columns[*i].empty(cell + 1)) {
                continue;
            }
            let v = self.cell(c, cell);
            if v.iter().all(|v| *v <= 0.0) {
                continue;
            }
            for step in (0..8).rev() {
                let y = cell as i32 * 8 + step;
                if y < floor {
                    break;
                }
                if lerp3(step as f64 / 8.0, tx, tz, v) > 0.0 {
                    return Some(y);
                }
            }
        }
        None
    }

    fn cell(&mut self, c: [usize; 4], cell: usize) -> [f64; 8] {
        let t = self.terrain.unwrap();
        let mut get = |i: usize, level: usize| self.columns[c[i]].value(t, level);
        [get(0, cell), get(0, cell + 1), get(2, cell), get(2, cell + 1), get(1, cell), get(1, cell + 1), get(3, cell), get(3, cell + 1)]
    }

    pub fn surface(&mut self, x: i32, z: i32) -> i32 {
        if self.terrain.is_none() {
            return FLAT;
        }
        self.top_solid(x, z, SEA).map_or(SEA, |y| y + 1)
    }

    pub fn spawn_block(&mut self, chunk: (i32, i32)) -> Option<(i32, i32)> {
        let (left, top) = (chunk.0 * 16, chunk.1 * 16);
        let mut columns = (left..left + 16).flat_map(|x| (top..top + 16).map(move |z| (x, z)));
        columns.find(|(x, z)| BIOMES[self.biome(*x, *z) as usize].grass && self.top_solid(*x, *z, SEA - 1).is_some())
    }

    pub fn floor(&mut self, x: i32, z: i32) -> i32 {
        self.top_solid(x, z, 0).map_or(0, |y| y + 1)
    }

    pub fn solid(&mut self, x: i32, y: i32, z: i32, water: bool) -> bool {
        if water && y < SEA {
            return true;
        }
        if !(0..256).contains(&y) {
            return false;
        }
        let c = self.corners(x, z);
        let v = self.cell(c, (y >> 3) as usize);
        lerp3((y & 7) as f64 / 8.0, (x & 3) as f64 / 4.0, (z & 3) as f64 / 4.0, v) > 0.0
    }
}
