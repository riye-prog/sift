// Ranked 6.1.1, RNG base version 2 with modified piglin bartering enabled.
use crate::rng::Rng;
use serde::{Deserialize, Serialize};

pub const ITEMS: [&str; 17] = [
    "Soul Speed book",
    "Iron boots",
    "Fire resistance",
    "Splash fire res.",
    "Iron nuggets",
    "Quartz",
    "Glowstone dust",
    "Magma cream",
    "Ender pearls",
    "String",
    "Fire charges",
    "Gravel",
    "Leather",
    "Nether bricks",
    "Obsidian",
    "Crying obsidian",
    "Soul sand",
];
pub const PEARL: usize = 8;
pub const OBS: usize = 14;
const WEIGHTS: [i32; 17] = [
    5, 8, 10, 10, 10, 20, 20, 20, 20, 20, 40, 40, 40, 40, 40, 40, 40,
];
const MIN: [i32; 17] = [1, 1, 1, 1, 9, 8, 5, 2, 4, 8, 1, 8, 4, 4, 1, 1, 4];
const MAX: [i32; 17] = [1, 1, 1, 1, 36, 16, 12, 6, 8, 24, 5, 16, 10, 16, 1, 3, 16];

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Barter {
    pub gold: i32,
    pub counts: [i32; 17],
    pub exact: [bool; 17],
}

impl Default for Barter {
    fn default() -> Self {
        Self {
            gold: 72,
            counts: [0; 17],
            exact: [false; 17],
        }
    }
}

impl Barter {
    pub fn possible(&self) -> bool {
        (1..=999).contains(&self.gold)
            && self.counts.iter().enumerate().all(|(i, &n)| {
                let cap = if i == PEARL {
                    3 * ((self.gold + 71) / 72)
                } else {
                    self.gold
                };
                (0..=cap * MAX[i]).contains(&n)
                    && (!self.exact[i] || (n + MAX[i] - 1) / MAX[i] * MIN[i] <= n)
            })
            && self
                .counts
                .iter()
                .enumerate()
                .map(|(i, n)| (n + MAX[i] - 1) / MAX[i])
                .sum::<i32>()
                <= self.gold
    }
    pub fn accepts(&self, totals: &[i32; 17]) -> bool {
        totals.iter().enumerate().all(|(i, &n)| {
            if self.exact[i] {
                n == self.counts[i]
            } else {
                n >= self.counts[i]
            }
        })
    }
}

fn roll(r: &mut Rng) -> (usize, i32) {
    let mut pick = r.int(WEIGHTS.iter().sum());
    for (i, w) in WEIGHTS.iter().enumerate() {
        pick -= w;
        if pick < 0 {
            if i < 2 {
                // Enchant randomly picks from a one-entry list, then rolls Soul Speed.
                r.int(1);
                r.int(3);
            }
            return (i, r.between(MIN[i], MAX[i]));
        }
    }
    unreachable!()
}

pub fn totals(seed: u64, gold: i32) -> [i32; 17] {
    let mut base = Rng::new(seed.wrapping_add(4_262_064_045));
    base.skip(6); // Barters use the fourth nextLong from the server RNG.
    let mut rng = Rng::new(base.long() as u64);
    let mut counts = [0; 17];
    let mut pearls = Vec::with_capacity(3);
    let mut obsidian = Vec::with_capacity(6);
    let mut slot = 72;
    for _ in 0..gold {
        let (mut item, mut count) = roll(&mut rng);
        if slot >= 72 {
            slot = 0;
            // The first loot roll precedes the shuffle, including on later batches.
            let mut order: [i32; 72] = std::array::from_fn(|i| i as i32);
            rng.shuffle(&mut order);
            pearls.extend_from_slice(&order[..3]);
            obsidian.extend_from_slice(&order[3..9]);
        }
        let mut rerolls = 0;
        while item == PEARL && pearls.is_empty() {
            rerolls += 1;
            (item, count) = roll(&mut rng)
        }
        match item {
            PEARL => {
                pearls.remove(0);
            }
            OBS => {
                if !obsidian.is_empty() {
                    obsidian.remove(0);
                }
            }
            _ => {
                if let Some(idx) = pearls.iter().position(|&v| v == slot) {
                    pearls.remove(idx);
                    item = PEARL;
                    count = rng.between(4, 8);
                } else if let Some(idx) = obsidian.iter().position(|&v| v == slot) {
                    if rerolls == 0 {
                        obsidian.remove(idx);
                    }
                    item = OBS;
                    count = 1;
                }
            }
        }
        // Ranked counts the outer trade and any nested rerolls after the first.
        slot += rerolls.max(1);
        counts[item] += count;
    }
    counts
}

pub fn describe(items: &[i32; 17]) -> Vec<String> {
    ITEMS
        .iter()
        .zip(items)
        .filter(|(_, n)| **n > 0)
        .map(|(name, n)| format!("{name} x{n}"))
        .collect()
}

#[test]
fn ranked_java_reference() {
    for row in "-49 32 1 1 1 1 0 16 0 8 10 42 3 25 9 31 5 6 56
-49 72 1 1 2 3 0 16 13 11 17 82 25 98 38 59 7 17 103
-49 73 1 2 2 3 0 16 13 11 17 82 25 98 38 59 7 17 103
-49 216 2 3 7 5 79 138 59 45 48 269 67 233 118 199 22 47 210
1 32 0 0 0 1 68 23 21 0 18 33 2 33 14 59 4 1 0
1 72 0 1 0 1 68 69 44 10 18 33 23 81 58 80 8 8 26
1 73 0 1 0 1 68 69 44 10 18 33 23 81 58 80 9 8 26
1 216 0 6 2 2 114 151 99 35 59 137 66 242 148 200 25 43 170"
        .lines()
    {
        let a: Vec<i32> = row.split_whitespace().map(|n| n.parse().unwrap()).collect();
        assert_eq!(
            totals(a[0] as u64, a[1]),
            a[2..],
            "seed {} gold {}",
            a[0],
            a[1]
        );
    }
}
