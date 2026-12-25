use crate::engine::{Effort, Engine};
use crate::filter::{Filter, Start};
use crate::loot::Haul;
use crate::rng::Rng;
use eframe::egui::Context;
use serde::{Deserialize, Serialize};
use std::io::{self, Read};
use std::path::Path;
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering::Relaxed},
    mpsc,
};
use std::time::{Duration, Instant};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) struct Key {
    filter: Filter,
    effort: Effort,
}

impl Key {
    pub(crate) fn new(filter: &Filter, effort: Effort) -> Self {
        let mut filter = filter.active();
        filter.rules.retain(|r| filter.starts[r.start as usize]);
        filter.rules.sort_by_key(|r| (r.start as usize, r.item, r.enchant, r.count));
        filter.smith = filter.starts[Start::Village as usize] && filter.needs_smith();
        if !filter.starts[Start::Portal as usize] {
            filter.portal_ready = false;
        }
        if filter.starts == [false, true, false, false, false] {
            filter.iron = 0;
        }
        if filter.bastion_distance == 0 {
            filter.bastions = [true; 4];
        }
        Self { filter, effort }
    }

    fn baseline(&self) -> Self {
        let mut baseline = self.clone();
        baseline.filter.rules.clear();
        baseline
    }
}

#[derive(Clone, Copy, Default, Serialize, Deserialize)]
pub(crate) struct Sample {
    millis: u64,
    matches: [u64; 5],
}

impl Sample {
    pub(crate) fn new(time: Duration, matches: [u64; 5]) -> Self {
        Self { millis: time.as_millis().try_into().unwrap_or(u64::MAX), matches }
    }

    pub(crate) fn count(self) -> u64 {
        self.matches.into_iter().fold(0, u64::saturating_add)
    }

    fn seconds(self) -> f64 {
        self.millis as f64 / 1_000.0
    }

    fn plus(self, other: Self) -> Self {
        Self { millis: self.millis.saturating_add(other.millis), matches: std::array::from_fn(|i| self.matches[i].saturating_add(other.matches[i])) }
    }
}

#[derive(Default, Serialize, Deserialize)]
pub(crate) struct History(Vec<(Key, Sample)>);

impl History {
    const LIMIT: usize = 64;

    pub(crate) fn get(&self, key: &Key) -> Sample {
        self.0.iter().find(|(previous, _)| previous == key).map_or(Sample::default(), |(_, sample)| *sample)
    }

    pub(crate) fn record(&mut self, key: Key, sample: Sample) {
        if sample.millis >= 1_000 {
            let total = self.get(&key).plus(sample);
            self.0.retain(|(old, _)| *old != key);
            self.0.insert(0, (key, total));
            self.0.truncate(Self::LIMIT);
        }
    }

    pub(crate) fn load(path: &Path) -> Self {
        let Ok(file) = std::fs::File::open(path) else { return Self::default() };
        let mut history: Self = serde_json::from_reader(file.take(1_048_576)).unwrap_or_default();
        history.0.truncate(Self::LIMIT);
        history
    }

    pub(crate) fn record_at(&mut self, path: &Path, key: Key, sample: Sample) -> io::Result<()> {
        if sample.millis < 1_000 {
            return Ok(());
        }
        let parent = path.parent().ok_or(io::ErrorKind::InvalidInput)?;
        std::fs::create_dir_all(parent)?;
        // The lock must have its own stable inode, since persisting the JSON replaces its inode.
        let lock = std::fs::OpenOptions::new().read(true).write(true).create(true).truncate(false).open(path.with_extension("lock"))?;
        lock.lock()?;
        let mut merged = Self::load(path);
        merged.record(key, sample);
        let mut file = tempfile::NamedTempFile::new_in(parent)?;
        serde_json::to_writer(file.as_file_mut(), &merged)?;
        file.persist(path)?;
        *self = merged;
        Ok(())
    }
}

#[derive(Clone, Copy)]
pub(crate) enum Odds {
    Certain,
    Measured(f64),
    Upper(f64),
}

#[derive(Clone, Copy)]
pub(crate) struct Estimate {
    pub(crate) per_second: f64,
    pub(crate) upper: bool,
    pub(crate) source: &'static str,
}

impl Estimate {
    pub(crate) fn make(exact: Sample, baseline: Option<(Sample, [Odds; 5])>) -> Option<Self> {
        let elapsed = exact.seconds();
        let hits = exact.count();
        let projected = baseline.filter(|(base, _)| base.millis > 0 && base.count() > 0).map(|(base, odds)| {
            let mut upper = false;
            let expected: f64 = base
                .matches
                .into_iter()
                .zip(odds)
                .map(|(count, chance)| {
                    let probability = match chance {
                        Odds::Certain => 1.0,
                        Odds::Measured(p) => p,
                        Odds::Upper(p) => {
                            upper |= count > 0;
                            p
                        }
                    };
                    count as f64 * probability
                })
                .sum();
            (expected / base.seconds(), upper)
        });
        let (rate, upper, source) = match (hits, projected) {
            (20.., _) | (1.., None | Some((_, true))) => (hits as f64 / elapsed, false, "Search data"),
            (1.., Some((prior, false))) => ((hits as f64 + 5.0 * prior) / (elapsed + 5.0), false, "Search data + prediction"),
            (0, Some((prior, false))) if prior * elapsed < 3.0 => (prior, false, "Predicted"),
            (0, Some((prior, true))) => (if elapsed > 0.0 { prior.min(3.0 / elapsed) } else { prior }, true, "Rough upper estimate"),
            (0, _) if elapsed >= 1.0 => (3.0 / elapsed, true, "No matches in search data"),
            _ => return None,
        };
        (rate.is_finite() && rate > 0.0).then_some(Self { per_second: rate, upper, source })
    }

    pub(crate) fn lines(self) -> (String, String) {
        let mark = if self.upper { "<" } else { "~" };
        let rate = |seconds| number(self.per_second * seconds);
        let words = format!("{mark}{}/s   {mark}{}/min   {mark}{}/hour", rate(1.0), rate(60.0), rate(3_600.0));
        let eta = if self.upper { "No reliable ETA yet".into() } else { format!("About {} per match", span(1.0 / self.per_second)) };
        (words, eta)
    }
}

fn number(value: f64) -> String {
    if value < 0.001 || value >= 1e9 {
        format!("{value:.1e}")
    } else if value < 1.0 {
        format!("{value:.4}").trim_end_matches('0').to_string()
    } else if value < 10.0 {
        format!("{value:.1}").trim_end_matches('0').trim_end_matches('.').to_string()
    } else {
        let step = 10.0_f64.powf((value.log10().floor() - 2.0).max(0.0));
        let rounded = (value / step).round() * step;
        let words = format!("{rounded:.0}");
        let mut out = String::new();
        for (index, digit) in words.chars().enumerate() {
            if index > 0 && (words.len() - index).is_multiple_of(3) {
                out.push(',');
            }
            out.push(digit);
        }
        out
    }
}

fn span(seconds: f64) -> String {
    let (unit, suffix) = [(31_557_600.0, "y"), (86_400.0, "d"), (3_600.0, "h"), (60.0, "m"), (1.0, "s"), (0.001, "ms")]
        .into_iter()
        .find(|(unit, _)| seconds >= *unit)
        .unwrap_or((0.001, "ms"));
    let value = seconds / unit;
    let words = format!("{value:.1}");
    format!("{}{suffix}", words.trim_end_matches('0').trim_end_matches('.'))
}

struct Projection {
    odds: [Odds; 5],
    calibration: Option<Sample>,
}

struct Job {
    key: Key,
    calibrating: bool,
    stop: Arc<AtomicBool>,
    answer: mpsc::Receiver<Option<Projection>>,
}

#[derive(Default)]
pub(crate) struct Predictor {
    job: Option<Job>,
    prediction: Option<(Key, [Odds; 5])>,
    calibration: Option<(Key, Sample)>,
}

impl Predictor {
    pub(crate) fn sampling(&self) -> bool {
        self.job.is_some()
    }

    pub(crate) fn cancel(&self) {
        if let Some(job) = &self.job {
            job.stop.store(true, Relaxed);
        }
    }

    pub(crate) fn get(&mut self, key: &Key, history: &History, live: Option<Sample>, repaint: &Context) -> Option<Estimate> {
        if let Some(job) = &self.job {
            if job.key != *key || (job.calibrating && live.is_some()) {
                self.cancel();
            }
            match job.answer.try_recv() {
                Ok(result) => {
                    if let Some(projection) = result {
                        if let Some(sample) = projection.calibration {
                            self.calibration = Some((job.key.baseline(), sample));
                        }
                        self.prediction = Some((job.key.clone(), projection.odds));
                    }
                    self.job = None;
                }
                Err(mpsc::TryRecvError::Disconnected) => self.job = None,
                Err(mpsc::TryRecvError::Empty) => repaint.request_repaint_after(Duration::from_millis(200)),
            }
        }
        let exact = history.get(key).plus(live.unwrap_or_default());
        let baseline = key.baseline();
        // When no loot is configured, exact history is not an independent prior.
        let uses_loot = baseline != *key;
        let past = if uses_loot { history.get(&baseline) } else { Sample::default() };
        let calibration = self.calibration.as_ref().filter(|(k, _)| *k == baseline).map(|(_, s)| *s);
        let prediction = self.prediction.as_ref().filter(|(k, _)| k == key);
        let known = if uses_loot { past } else { exact };
        let calibrate = live.is_none() && known.count() < 5 && calibration.is_none();
        let can_predict = if uses_loot { live.is_none() || past.plus(calibration.unwrap_or_default()).count() > 0 } else { calibrate };
        if self.job.is_none() && prediction.is_none() && exact.count() < 20 && can_predict {
            self.job = Some(Self::start(key.clone(), calibrate));
            repaint.request_repaint_after(Duration::from_millis(200));
        }
        if uses_loot {
            let prior = prediction.map(|(_, odds)| (past.plus(calibration.unwrap_or_default()), *odds));
            Estimate::make(exact, prior)
        } else if exact.millis != 0 {
            Estimate::make(exact, calibration.map(|base| (base, [Odds::Certain; 5])))
        } else {
            calibration.and_then(|base| Estimate::make(Sample::default(), Some((base, [Odds::Certain; 5]))).or_else(|| Estimate::make(base, None)))
        }
    }

    fn start(key: Key, calibrate: bool) -> Job {
        let stop = Arc::new(AtomicBool::new(false));
        let cancelled = stop.clone();
        let filter = key.filter.clone();
        let base = key.baseline();
        let (send, answer) = mpsc::channel();
        std::thread::spawn(move || {
            let odds = Start::ALL.map(|start| loot_odds(&filter, start, &cancelled));
            if cancelled.load(Relaxed) {
                let _ = send.send(None);
                return;
            }
            let calibration = calibrate.then(|| {
                let mut engine = Engine::start(base.filter, base.effort, Vec::new());
                let duration = Duration::from_secs(3);
                while engine.began.elapsed() < duration && !cancelled.load(Relaxed) {
                    std::thread::sleep(Duration::from_millis(50));
                }
                let elapsed = engine.began.elapsed();
                engine.stop();
                Sample::new(elapsed, engine.shared.tally().matches)
            });
            let _ = send.send((!cancelled.load(Relaxed)).then_some(Projection { odds, calibration }));
        });
        Job { key, calibrating: calibrate, stop, answer }
    }
}

impl Drop for Predictor {
    fn drop(&mut self) {
        self.cancel();
    }
}

fn loot_odds(filter: &Filter, start: Start, stop: &AtomicBool) -> Odds {
    let rules: Vec<_> = filter.rules_for(start).collect();
    if rules.is_empty() || !filter.starts[start as usize] {
        return Odds::Certain;
    }
    let mut rng = Rng::new(17 + start as u64);
    let began = Instant::now();
    let (mut draws, mut good) = (0, 0);
    for _ in 0..384 {
        for _ in 0..1024 {
            let haul = Haul::draw(start, &mut rng);
            let eligible = if start == Start::Portal { !filter.portal_ready || haul.has_lighter() } else { haul.iron() >= filter.iron };
            if eligible {
                draws += 1;
                good += rules.iter().all(|r| r.met(&haul)) as u32;
            }
        }
        if good >= 200 || began.elapsed() >= Duration::from_millis(250) || stop.load(Relaxed) {
            break;
        }
    }
    if good >= 5 {
        Odds::Measured(f64::from(good) / f64::from(draws))
    } else {
        Odds::Upper(((f64::from(good) + 3.0 + 2.0 * f64::from(good).sqrt()) / f64::from(draws.max(1))).min(1.0))
    }
}
