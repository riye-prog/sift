use sift::{
    barter, end,
    filter::{Filter, Hit, Mode},
    search::{Shared, Worker},
};

fn find(f: Filter) -> Hit {
    assert_eq!(f.problem(), None);
    let shared = Shared::first_match(f);
    let mut worker = Worker::new(&shared, 11771);
    for _ in 0..1000 {
        worker.unit();
        if let Some(h) = shared.best().pop() {
            return h;
        }
    }
    panic!("no match");
}

#[test]
fn isolated_filters_and_exports() {
    let mut f = Filter {
        mode: Mode::End,
        starts: [false; 5],
        bastions: [false; 4],
        ..Default::default()
    };
    f.end.spawns = [false, false, true];
    f.end.pillars = [false; 10];
    f.end.pillars[4] = true;
    f.end.back = false;
    f.end.rng_seed = Some(1);
    f.end.flyaway_max = 91;
    let hit = find(f.clone());
    let e = hit.end.unwrap();
    assert_eq!(e.spawn, 2);
    assert!(e.front && e.pillar == 88 && e.node <= 80);
    assert_eq!(Some(e), f.end.check(hit.seed as u64));
    assert!(hit.line().contains("Overhang") && !hit.line().contains("village"));
    f.end.spawns = [false; 3];
    f.mode = Mode::Nether;
    f.bastions = [false, false, true, false];
    f.entry = (-9, 17);
    let h = find(f.clone());
    let (kind, x, z, d) = h.bastion.unwrap();
    assert_eq!(kind, 2);
    assert_eq!(d, (((x + 9).pow(2) + (z - 17).pow(2)) as f64).sqrt() as i32);
    assert!(d <= 128 && h.fortress.unwrap().2 <= 240 && h.end.is_none());
    assert!(h.line().contains("entry -9 17"));
    f.mode = Mode::Overworld;
    f.starts[1] = true;
    f.bastions = [false; 4];
    let ow = find(f.clone());
    assert!(ow.end.is_none() && ow.bastion.is_none() && ow.fortress.is_none());
    f.mode = Mode::Combined;
    assert!(f.problem().is_some());
    f.end = Default::default();
    f.end.spawns = [true, false, false];
    f.bastions = [true; 4];
    let h = find(f);
    assert_eq!(h.end.unwrap().spawn, 0);
    assert!(h.bastion.is_some() && h.fortress.is_some());
}

#[test]
fn ranked_gold_budget() {
    let mut f = Filter {
        mode: Mode::Rng,
        starts: [false; 5],
        bastions: [false; 4],
        ..Default::default()
    };
    f.barter.gold = 32;
    f.barter.counts[8] = 12;
    f.barter.counts[14] = 4;
    f.barter.exact[14] = true;
    f.barter.counts[9] = 12;
    let h = find(f.clone());
    let (gold, t) = h.trades.unwrap();
    assert_eq!(gold, 32);
    assert_eq!(t, barter::totals(h.seed as u64, 32));
    assert!(t[8] >= 12 && t[14] == 4 && t[9] >= 12);
    assert!(h.line().contains("Ranked RNG") && h.line().contains("Obsidian x4"));
    f.barter.gold = 1;
    assert!(f.problem().is_some());
    assert_eq!(end::ranked_offset(5), None);
}

#[test]
fn older_filters_remain_usable() {
    let old: Filter = serde_json::from_str(r#"{"iron":7}"#).unwrap();
    assert_eq!(old.iron, 7);
    assert!(!old.check_end());
    assert_eq!(old.mode, Mode::Combined);
}
