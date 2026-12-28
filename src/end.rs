use crate::{rng::Rng, terrain::Terrain};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct EndFilter {
    pub rng_seed: Option<i64>,
    pub flyaway_max: i32,
    pub spawns: [bool; 3],
    pub front: bool,
    pub back: bool,
    pub pillars: [bool; 10],
    pub min_y: i32,
    pub max_y: i32,
}

impl Default for EndFilter {
    fn default() -> Self {
        Self {
            rng_seed: None,
            flyaway_max: 125,
            spawns: [true; 3],
            front: true,
            back: true,
            pillars: [true; 10],
            min_y: 73,
            max_y: 100,
        }
    }
}

pub const SPAWNS: [&str; 3] = ["Open", "Buried", "Overhang"];

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Setup {
    pub spawn: usize,
    pub front: bool,
    pub pillar: i32,
    pub node: i32,
    pub rng_seed: Option<i64>,
}

impl Setup {
    pub fn side(self) -> &'static str {
        if self.front { "Front" } else { "Back" }
    }
    pub fn flight(self) -> String {
        match self.rng_seed.and_then(ranked_offset) {
            Some(offset) => format!("~Y{:.1}", self.node as f32 + offset),
            None => format!("~Y{} to {}", self.node + 10, self.node + 25),
        }
    }
    pub fn summary(self) -> String {
        format!(
            "{} · {} {} · node Y{} · flyaway {}",
            SPAWNS[self.spawn],
            self.side(),
            self.pillar,
            self.node,
            self.flight()
        )
    }
}

// Ranked v2 gives the path and height separate streams. A zero path roll
// picks the straight (1/8) route, outside the diagonal setup modeled here.
pub fn ranked_offset(seed: i64) -> Option<f32> {
    let mut base = Rng::new((seed as u64).wrapping_add(4_262_064_045));
    base.skip(2 * 13);
    if Rng::new(base.long() as u64).int(8) == 0 {
        return None;
    }
    let mut height = Rng::new(base.long() as u64);
    height.float();
    Some(10.0 + 15.0 * height.float())
}

pub fn tower(seed: u64) -> (bool, usize) {
    let mut order = [0, 1, 2, 3, 4, 5, 6, 7, 8, 9];
    Rng::new(Rng::new(seed).long() as u64 & 65535).shuffle(&mut order);
    let front = order[0] > order[5];
    (front, order[if front { 9 } else { 4 }])
}

impl EndFilter {
    pub fn upper_offset(&self) -> Option<f32> {
        self.rng_seed.map_or(Some(25.0), ranked_offset)
    }
    pub fn accepts_tower(&self, seed: u64) -> bool {
        let (front, i) = tower(seed);
        self.pillars[i] && if front { self.front } else { self.back }
    }
    pub fn check(&self, seed: u64) -> Option<Setup> {
        let (front, i) = tower(seed);
        if !self.pillars[i] || !(if front { self.front } else { self.back }) {
            return None;
        }
        let terrain = Terrain::build(seed, false);
        let (x, z) = if front { (28, -29) } else { (-29, 28) };
        // The heightmap returns the first air block. Middle nodes add 5 + 10.
        let node = (surface(&terrain, x, z) + 1 + 15).max(73);
        if !(self.min_y..=self.max_y).contains(&node)
            || node as f32 + self.upper_offset()? > self.flyaway_max as f32
        {
            return None;
        }
        // The platform clears Y49..51. Check the center and the island-facing
        // edge separately so a lip above the exit isn't a full cage.
        let spawn = if surface(&terrain, 100, 0) >= 52 {
            1
        } else if surface(&terrain, 98, 0) >= 52 {
            2
        } else {
            0
        };
        self.spawns[spawn].then_some(Setup {
            spawn,
            front,
            pillar: 76 + 3 * i as i32,
            node,
            rng_seed: self.rng_seed,
        })
    }
}

// Only the central island contributes at these coordinates. Interpolate the
// 8 x 4 x 8 density grid before testing for solid end stone.
fn surface(t: &Terrain, x: i32, z: i32) -> i32 {
    let level = |y: i32| {
        let corner = |a: i32, b: i32| {
            let depth = (100.0 - 8.0 * ((a * a + b * b) as f32).sqrt()).min(80.0) as f64 - 8.0;
            let d = t.scaled_density(a, y, b, 1368.824, 684.412) + depth;
            let top = d + (-3000.0 - d) * ((y - 14).max(0) as f64 / 64.0);
            -30.0 + (top + 30.0) * ((y - 1) as f64 / 7.0).clamp(0.0, 1.0)
        };
        let row = |b| {
            let left = corner(x >> 3, b);
            left + (corner((x >> 3) + 1, b) - left) * ((x & 7) as f64 / 8.0)
        };
        let near = row(z >> 3);
        if z & 7 == 0 {
            near
        } else {
            near + (row((z >> 3) + 1) - near) * ((z & 7) as f64 / 8.0)
        }
    };
    let mut above = level(19);
    for y in (2..19).rev() {
        let below = level(y);
        for i in (0..4).rev() {
            if below + (above - below) * (i as f64 / 4.0) > 0.0 {
                return y * 4 + i;
            }
        }
        above = below;
    }
    0
}

#[test]
fn reference_heights() {
    // Cubiomes e61f905, MC_1_16. Seed, platform, lip, front and back.
    for line in "0 56 56 63 59
1 56 57 58 59
2 0 0 63 61
3 0 0 61 63
4 58 59 62 61
5 0 0 57 63
6 32 33 60 61
7 0 0 58 50
8 42 42 58 59
9 56 56 60 61
26 47 56 65 63
999 36 38 58 58"
        .lines()
    {
        let v: Vec<i32> = line
            .split_whitespace()
            .map(|s| s.parse().unwrap())
            .collect();
        let t = Terrain::build(v[0] as u64, false);
        for ((x, z), &h) in [(100, 0), (98, 0), (28, -29), (-29, 28)]
            .into_iter()
            .zip(&v[1..])
        {
            assert_eq!(surface(&t, x, z), h, "seed {} at {x},{z}", v[0]);
        }
    }
}

#[test]
fn diagonal_towers_and_ranked_flight() {
    assert_eq!(tower(1), (false, 8));
    assert_eq!(tower((-1i64) as u64), (true, 4));
    assert_eq!(ranked_offset(5), None);
    assert!((ranked_offset(1).unwrap() - 10.504771).abs() < 0.00001);
    let mut f = EndFilter::default();
    let e = f.check(1).unwrap();
    assert_eq!((e.spawn, e.node, e.pillar), (1, 75, 100));
    assert_eq!(f.check(2).unwrap().spawn, 0);
    assert_eq!(f.check(26).unwrap().spawn, 2);
    f.flyaway_max = 86;
    assert!(f.check(1).is_none());
    f.rng_seed = Some(1);
    assert!(f.check(1).is_some());
    f.flyaway_max = 85;
    assert!(f.check(1).is_none());
}
