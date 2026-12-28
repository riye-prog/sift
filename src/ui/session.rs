use super::{App, Effort, FARTHEST, Filter, Hit, KINDS, Mode, Results, TABS};
use crate::loot::{BOOK, ROMAN};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::fs::{self, File, OpenOptions};
use std::io::{self, BufRead, BufReader, Write};
use std::path::PathBuf;
use std::time::{Duration, Instant};

#[derive(Serialize, Deserialize, PartialEq)]
struct Snapshot {
    filter: Filter,
    effort: Effort,
    tab: usize,
    nether: [(bool, i32); 2],
    results: [Results; 5],
}

impl Snapshot {
    fn capture(app: &App) -> Self {
        let mut results = app.saved.clone();
        let mut before = app.before;
        if let Some(engine) = &app.engine {
            before.0 += engine.shared.tally().found;
            before.1 += engine.began.elapsed();
        }
        results[app.filter.mode as usize] = Results {
            hits: app.hits.clone(),
            searched: app.searched.clone(),
            chosen: app.chosen,
            before,
        };
        Self {
            filter: app.filter.clone(),
            effort: app.effort,
            tab: app.tab,
            nether: app.nether,
            results,
        }
    }

    fn valid(&self) -> bool {
        // Restored rows and filters feed indexed lookups in the UI and search workers.
        let f = &self.filter;
        self.tab < TABS.len()
            && (16..=256).contains(&f.start_distance)
            && (0..=30).contains(&f.iron)
            && (0..=FARTHEST).contains(&f.bastion_distance)
            && (0..=FARTHEST).contains(&f.fortress_distance)
            && self.nether.iter().all(|(_, d)| (8..=FARTHEST).contains(d))
            && [f.entry.0, f.entry.1].iter().all(|v| (-128..=128).contains(v))
            && (1..=999).contains(&f.barter.gold)
            && f.barter.counts.iter().all(|c| (0..=999).contains(c))
            && f.rules.iter().all(|r| {
                (1..=99).contains(&r.count)
                    && (r.item as usize) < BOOK.items.len()
                    && r.enchant
                        .is_none_or(|(i, level)| (i as usize) < BOOK.enchants.len() && (level as usize) < ROMAN.len())
            })
            && self.results.iter().enumerate().all(|(slot, list)| {
                list.before.0 < u64::MAX / 2
                    && list.before.1.as_secs() < u64::MAX / 2
                    && list.searched.as_ref().is_none_or(|f| f.mode as usize == slot)
                    && list.hits.iter().all(|h| {
                        h.mode as usize == slot
                            && (h.mode == Mode::Rng) == h.trades.is_some()
                            && (h.mode != Mode::End || h.end.is_some())
                            && h.end
                                .is_none_or(|e| e.spawn < crate::end::SPAWNS.len() && (73..=100).contains(&e.node))
                            && h.bastion.is_none_or(|b| (b.0 as usize) < KINDS.len())
                    })
            })
    }

    fn apply(mut self, app: &mut App) {
        let active = std::mem::take(&mut self.results[self.filter.mode as usize]);
        app.saved = self.results;
        app.hits = active.hits;
        app.searched = active.searched;
        app.chosen = active.chosen.filter(|seed| app.hits.iter().any(|hit| hit.seed == *seed));
        app.before = active.before;
        app.filter = self.filter;
        app.effort = self.effort;
        app.tab = self.tab;
        app.nether = self.nether;
    }
}

pub(super) struct Store {
    path: PathBuf,
    archive: PathBuf,
    known: Option<HashSet<String>>,
    previous: Option<Vec<u8>>,
    checked: Instant,
    save_error: Option<&'static str>,
    archive_error: bool,
}

impl Store {
    pub(super) fn local() -> Option<Self> {
        let home = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE"))?;
        Some(Self::new(
            crate::look::settings_dir()?.join("results-v1.json"),
            PathBuf::from(home).join("Sift Found Seeds.txt"),
        ))
    }

    fn new(path: PathBuf, archive: PathBuf) -> Self {
        Self {
            path,
            archive,
            known: None,
            previous: None,
            checked: Instant::now(),
            save_error: None,
            archive_error: false,
        }
    }

    pub(super) fn due(&self) -> bool {
        self.checked.elapsed() >= Duration::from_secs(5)
    }

    pub(super) fn warning(&self) -> Option<&'static str> {
        if self.save_error.is_some() {
            self.save_error
        } else if self.archive_error {
            Some("Could not write Sift Found Seeds.txt")
        } else {
            None
        }
    }

    fn read(&self) -> io::Result<Option<Vec<u8>>> {
        match fs::read(&self.path) {
            Ok(data) => Ok(Some(data)),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e),
        }
    }

    fn load(&mut self) -> io::Result<Option<Snapshot>> {
        self.previous = self.read()?;
        let Some(bytes) = &self.previous else { return Ok(None) };
        if let Ok(snapshot) = serde_json::from_slice::<Snapshot>(bytes)
            && snapshot.valid()
        {
            return Ok(Some(snapshot));
        }
        // Keep the unreadable file available for recovery before starting over.
        let mut backup = tempfile::Builder::new()
            .prefix("unreadable-results-")
            .suffix(".json")
            .tempfile_in(self.path.parent().ok_or(io::ErrorKind::InvalidInput)?)?;
        backup.write_all(bytes)?;
        backup.keep()?;
        Err(io::ErrorKind::InvalidData.into())
    }

    fn save(&mut self, state: Snapshot) -> io::Result<()> {
        self.checked = Instant::now();
        let data = serde_json::to_vec(&state)?;
        if self.previous.as_ref() == Some(&data) {
            return Ok(());
        }
        let parent = self.path.parent().ok_or(io::ErrorKind::InvalidInput)?;
        fs::create_dir_all(parent)?;
        let lock = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(self.path.with_extension("lock"))?;
        lock.try_lock().map_err(io::Error::from)?;
        // An older window must not replace a newer window's saved lists on exit.
        if self.read()? != self.previous {
            return Err(io::ErrorKind::AlreadyExists.into());
        }
        let mut file = tempfile::NamedTempFile::new_in(parent)?;
        file.write_all(&data)?;
        file.as_file().sync_all()?;
        file.persist(&self.path)?;
        self.previous = Some(data);
        Ok(())
    }

    fn append(&mut self, hits: &[Hit]) -> io::Result<()> {
        if hits.is_empty() {
            return Ok(());
        }
        if self.known.is_none() {
            self.known = Some(match File::open(&self.archive) {
                Ok(file) => BufReader::new(file).lines().collect::<io::Result<_>>()?,
                Err(e) if e.kind() == io::ErrorKind::NotFound => HashSet::new(),
                Err(e) => return Err(e),
            });
        }
        let known = self.known.as_mut().unwrap();
        let fresh: Vec<_> = hits.iter().map(Hit::line).filter(|line| !known.contains(line)).collect();
        if !fresh.is_empty() {
            let mut file = OpenOptions::new().create(true).append(true).open(&self.archive)?;
            file.write_all((fresh.join("\n") + "\n").as_bytes())?;
            known.extend(fresh);
        }
        Ok(())
    }
}

impl App {
    pub(super) fn restore(&mut self, mut store: Store) {
        match store.load() {
            Ok(Some(snapshot)) => snapshot.apply(self),
            Ok(None) => {}
            Err(error) => {
                if error.kind() != io::ErrorKind::InvalidData {
                    store.previous = None;
                }
                self.say("Could not read previous results.".into());
            }
        }
        for list in &self.saved {
            store.archive_error |= store.append(&list.hits).is_err();
        }
        store.archive_error |= store.append(&self.hits).is_err();
        self.session = Some(store);
    }

    pub(super) fn archive_hits(&mut self) {
        if let Some(store) = &mut self.session {
            store.archive_error = store.append(&self.hits).is_err();
        }
    }

    pub(super) fn checkpoint(&mut self) {
        if self.session.is_none() {
            return;
        }
        let snapshot = Snapshot::capture(self);
        let store = self.session.as_mut().unwrap();
        store.save_error = match store.save(snapshot) {
            Ok(()) => None,
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => Some("Another Sift window saved results first."),
            Err(_) => Some("Could not save results. Check the settings folder."),
        };
    }

    pub(super) fn finish_session(&mut self) {
        self.predictor.cancel();
        if self.running() {
            self.halt();
        } else {
            self.checkpoint();
        }
        self.session = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        look::Look,
        search::{Shared, Worker},
    };
    use eframe::egui;
    use tempfile::TempDir;

    fn store(dir: &TempDir) -> Store {
        Store::new(dir.path().join("results.json"), dir.path().join("seeds.txt"))
    }

    fn open(dir: &TempDir) -> App {
        let mut app = App::empty(&egui::Context::default(), Look::Classic);
        app.restore(store(dir));
        app
    }

    fn populate(app: &mut App, mode: Mode, tab: usize) {
        app.switch(mode, tab);
        let shared = Shared::first_match(app.filter.clone());
        Worker::new(&shared, 11771).run();
        app.hits = shared.best();
        app.chosen = Some(app.hits[0].seed);
        app.searched = Some(app.filter.active());
        app.before = (7, Duration::from_secs(9));
        app.archive_hits();
    }

    #[test]
    fn quit_reopens_every_list_and_new_search_leaves_the_archive() {
        let dir = TempDir::new().unwrap();
        let mut app = open(&dir);
        app.effort = Effort::Low;
        app.filter.barter.gold = 32;
        for (mode, tab) in [
            (Mode::Combined, 0),
            (Mode::Overworld, 1),
            (Mode::Nether, 2),
            (Mode::Rng, 4),
            (Mode::End, 3),
        ] {
            populate(&mut app, mode, tab);
        }
        let expected = Snapshot::capture(&app);
        drop(app);
        let mut restored = open(&dir);
        assert!(!restored.running());
        assert!(Snapshot::capture(&restored) == expected);
        let archive = fs::read_to_string(store(&dir).archive).unwrap();
        assert_eq!(archive.lines().count(), 5);
        for result in expected.results {
            assert!(archive.lines().any(|line| line == result.hits[0].line()));
        }
        restored.reset();
        drop(restored);
        let empty = open(&dir);
        assert!(empty.hits.is_empty() && empty.saved.iter().all(|r| r.hits.is_empty()));
        assert_eq!(fs::read_to_string(store(&dir).archive).unwrap(), archive);
    }

    #[test]
    fn active_search_checkpoints_and_drains_on_exit() {
        let dir = TempDir::new().unwrap();
        let mut app = open(&dir);
        app.switch(Mode::Rng, 4);
        app.effort = Effort::Low;
        app.begin();
        let deadline = Instant::now() + Duration::from_secs(5);
        while app.hits.is_empty() && Instant::now() < deadline {
            std::thread::yield_now();
            app.refresh();
        }
        assert!(!app.hits.is_empty());
        app.session.as_mut().unwrap().checked -= Duration::from_secs(6);
        app.refresh();
        let checkpoint = store(&dir).load().unwrap().unwrap();
        assert_eq!(checkpoint.results[Mode::Rng as usize].hits, app.hits);
        app.finish_session();
        let restored = open(&dir);
        assert!(!restored.running());
        assert_eq!(restored.hits, app.hits);
        assert_eq!(restored.before, app.before);
        assert_eq!(restored.searched, Some(restored.filter.active()));
    }

    #[test]
    fn old_window_cannot_erase_new_results_and_log_failure_is_independent() {
        let dir = TempDir::new().unwrap();
        let mut old = open(&dir);
        let mut app = open(&dir);
        fs::create_dir(store(&dir).archive).unwrap();
        populate(&mut app, Mode::End, 3);
        assert!(app.session.as_ref().unwrap().archive_error);
        drop(app);
        old.reset();
        assert!(old.session.as_ref().unwrap().save_error.is_some());
        drop(old);
        assert!(!open(&dir).hits.is_empty());
    }

    #[test]
    fn corrupt_data_and_invalid_row_indexes_are_preserved_but_not_loaded() {
        let dir = TempDir::new().unwrap();
        let mut app = open(&dir);
        populate(&mut app, Mode::End, 3);
        app.hits[0].end.as_mut().unwrap().spawn = 100;
        drop(app);
        let path = store(&dir).path;
        for bytes in [fs::read(&path).unwrap(), b"{".to_vec()] {
            fs::write(&path, &bytes).unwrap();
            let fresh = open(&dir);
            assert!(fresh.hits.is_empty() && fresh.note.is_some());
            drop(fresh);
            assert!(
                fs::read_dir(dir.path()).unwrap().flatten().any(|f| {
                    f.file_name().to_string_lossy().starts_with("unreadable-results-") && fs::read(f.path()).unwrap() == bytes
                })
            );
        }
    }
}
