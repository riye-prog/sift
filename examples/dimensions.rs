use sift::{
    filter::{Filter, Hit, Mode},
    rng::split_mix,
    search::{Shared, Worker},
};
use std::time::Instant;

fn first(filter: Filter, state: u64) -> (Hit, f64) {
    let now = Instant::now();
    let shared = Shared::first_match(filter);
    Worker::new(&shared, state).run();
    let hit = shared.best().pop().unwrap();
    (hit, now.elapsed().as_secs_f64() * 1000.)
}
fn main() {
    let trials = std::env::args()
        .nth(1)
        .map(|s| s.parse::<usize>().unwrap())
        .unwrap_or(50);
    let mut random = 11771;
    println!("profile,trial,combined_ms,overworld_ms,nether_ms,end_ms");
    for profile in ["open", "strict", "targeted"] {
        let mut f = Filter::default();
        f.end.spawns = [true, false, false];
        if profile != "open" {
            f.end.pillars = [
                false, false, false, true, true, true, false, false, false, false,
            ];
            f.end.max_y = 78;
        }
        if profile == "targeted" {
            f.starts = [false, true, false, false, false];
            f.bastions = [false, false, true, false];
            f.bastion_distance = 96;
            f.fortress_distance = 160;
            f.end.back = false;
            f.end.pillars = [
                false, false, false, false, true, false, false, false, false, false,
            ];
        }
        for trial in 0..trials {
            let states: [u64; 4] = std::array::from_fn(|_| split_mix(&mut random));
            let combined = || first(f.clone(), states[0]);
            let separate = || {
                let (ow, a) = first(
                    Filter {
                        mode: Mode::Overworld,
                        ..f.clone()
                    },
                    states[1],
                );
                let entry = (ow.start_at.0 >> 3, ow.start_at.1 >> 3);
                let (nether, b) = first(
                    Filter {
                        mode: Mode::Nether,
                        entry,
                        ..f.clone()
                    },
                    states[2],
                );
                let (end, c) = first(
                    Filter {
                        mode: Mode::End,
                        ..f.clone()
                    },
                    states[3],
                );
                assert!(nether.bastion.is_some() && nether.fortress.is_some() && end.end.is_some());
                (a, b, c)
            };
            let ((hit, total), (a, b, c)) = if trial % 2 == 0 {
                (combined(), separate())
            } else {
                let split = separate();
                (combined(), split)
            };
            assert!(hit.end.is_some() && hit.bastion.is_some() && hit.fortress.is_some());
            println!("{},{trial},{total:.6},{a:.6},{b:.6},{c:.6}", profile);
        }
    }
}
