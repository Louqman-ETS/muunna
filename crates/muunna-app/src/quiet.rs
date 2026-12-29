//! Work from the right-click menu. It starts at once, without a window, and gets one only if it lasts.
//!
//! File Explorer may start one process per selected file. The first one does the work; the others
//! hand it their files and leave, so that a hundred files never make a hundred windows.

use crate::model::{Event, Goal, Model, config_dir};
use std::fs::{self, File, TryLockError};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::{Duration, Instant};

/// Work that ends before this never shows a window.
const PATIENCE: Duration = Duration::from_millis(2500);
/// Between two looks at the files handed over, while there is work.
const TURN: Duration = Duration::from_millis(50);
/// Files left by a process that died are not wanted any more.
const STALE: Duration = Duration::from_secs(60);

/// A title, then what there is to say of each file.
pub type Told = (&'static str, Vec<(PathBuf, String)>);

/// Works until the end, and returns what there is to say then; nothing when all went as expected, or when
/// another process took the files. `open` is called once if the work lasts, with the work as it is and
/// what follows, for a window to show.
pub fn run(files: Vec<PathBuf>, goal: Goal, open: impl FnOnce(Model, Receiver<Event>)) -> Option<Told> {
    let name = match goal {
        Goal::To(f) => format!("menu-{}", f.ext()),
        Goal::Lighter => "menu-compress".into(),
    };
    run_in(config_dir().map(|d| d.join(name)).as_deref(), files, goal, PATIENCE, open)
}

fn run_in(dir: Option<&Path>, files: Vec<PathBuf>, goal: Goal, patience: Duration, open: impl FnOnce(Model, Receiver<Event>)) -> Option<Told> {
    // Without a folder to meet in, each process works alone.
    let mut desk = match dir.map(|d| (d, sit(d, &files))) {
        Some((_, Ok(None))) => return None,
        Some((d, Ok(Some(lock)))) => Some((d, lock)),
        Some((_, Err(_))) | None => None,
    };
    let (tx, rx) = channel();
    let report = || {
        let tx = tx.clone();
        move |e| drop(tx.send(e))
    };
    let mut model = Model::asked(goal);
    model.join(files, report());
    let start = Instant::now();
    let mut open = Some(open);
    let mut window: Option<Sender<Event>> = None;
    while model.running {
        let first = rx.recv_timeout(TURN).ok();
        let mut news: Vec<Event> = first.into_iter().chain(rx.try_iter()).collect();
        news.iter().for_each(|e| model.apply(e.clone()));
        // Cancelled, it takes nothing more: who comes now starts afresh.
        if !model.running || model.cancelled() {
            desk = None;
        }
        let more = desk.as_ref().map(|(d, _)| take(d)).unwrap_or_default();
        if !more.is_empty() {
            news.push(model.join(more, report()));
        }
        if let Some(w) = &window {
            news.into_iter().for_each(|e| drop(w.send(e)));
        } else if model.running && start.elapsed() >= patience
            && let Some(open) = open.take()
        {
            let (tx, rx) = channel();
            window = Some(tx);
            open(model.clone(), rx);
        }
    }
    model.told()
}

/// Gives the right to work, or nothing once the files are in the hands of the process that has it.
fn sit(dir: &Path, files: &[PathBuf]) -> std::io::Result<Option<File>> {
    fs::create_dir_all(dir)?;
    let lock = File::options().create(true).write(true).truncate(false).open(dir.join("lock"))?;
    if free(&lock)? {
        return Ok(Some(lock));
    }
    let letter = post(dir, files)?;
    loop {
        if !letter.exists() {
            return Ok(None);
        }
        // The other one has ended without them.
        if free(&lock)? {
            return Ok(fs::remove_file(&letter).is_ok().then_some(lock));
        }
        std::thread::sleep(TURN);
    }
}

fn free(lock: &File) -> std::io::Result<bool> {
    match lock.try_lock() {
        Ok(()) => Ok(true),
        Err(TryLockError::WouldBlock) => Ok(false),
        Err(TryLockError::Error(e)) => Err(e),
    }
}

fn post(dir: &Path, files: &[PathBuf]) -> std::io::Result<PathBuf> {
    static N: AtomicU32 = AtomicU32::new(0);
    let to = dir.join(format!("{}-{}.txt", std::process::id(), N.fetch_add(1, Ordering::Relaxed)));
    let names: Vec<_> = files.iter().map(|f| f.to_string_lossy()).collect();
    // Renamed once complete, so that the reader never sees half a list.
    let tmp = to.with_extension("tmp");
    fs::write(&tmp, names.join("\0"))?;
    fs::rename(tmp, &to)?;
    Ok(to)
}

/// The files handed over since the last time.
fn take(dir: &Path) -> Vec<PathBuf> {
    let mut letters: Vec<PathBuf> =
        fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|e| e == "txt")).collect();
    letters.sort();
    let mut out = Vec::new();
    for l in letters {
        let old = fs::metadata(&l).and_then(|m| m.modified()).is_ok_and(|t| t.elapsed().is_ok_and(|a| a > STALE));
        let Ok(names) = fs::read_to_string(&l) else { continue };
        // Only once it is gone: a letter read twice would be worked on twice.
        if fs::remove_file(&l).is_ok() && !old {
            out.extend(names.split('\0').map(PathBuf::from));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Status;
    use muunna_core::Format;
    use std::sync::mpsc::RecvTimeoutError;

    fn temp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("muunna-quiet-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        d
    }

    fn write(d: &Path, n: usize) -> Vec<PathBuf> {
        let all: Vec<PathBuf> = (0..n).map(|i| d.join(format!("{i}.md"))).collect();
        all.iter().for_each(|f| fs::write(f, "# Title\n\ntext").unwrap());
        all
    }

    fn results(d: &Path) -> usize {
        fs::read_dir(d).unwrap().flatten().filter(|e| e.path().extension().is_some_and(|x| x == "html")).count()
    }

    #[test]
    fn short_work_never_asks_for_a_window() {
        let d = temp("short");
        let told = run_in(Some(&d.join("desk")), write(&d, 3), Goal::To(Format::Html), Duration::from_secs(60), |_, _| panic!("a window"));
        assert!(told.is_none() && results(&d) == 3);
        fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn what_fails_is_told() {
        let d = temp("failed");
        let mut files = write(&d, 1);
        files.extend([d.join("gone.md"), d.join("what.unknown")]);
        let (_, lines) = run_in(None, files.clone(), Goal::To(Format::Html), Duration::from_secs(60), |_, _| {}).unwrap();
        assert_eq!(lines.iter().map(|l| &l.0).collect::<Vec<_>>(), files[1..].iter().collect::<Vec<_>>());
        fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn a_window_follows_the_work_already_started() {
        let d = temp("window");
        let mut seen = None;
        let told = run_in(Some(&d.join("desk")), write(&d, 200), Goal::To(Format::Html), Duration::ZERO, |m, rx| seen = Some((m, rx)));
        let (mut m, rx) = seen.expect("a window");
        assert!(m.running && m.items.len() == 200 && m.target == Some(Format::Html) && m.folder.is_none());
        rx.iter().for_each(|e| m.apply(e));
        assert!(!m.running && m.finished() && m.items.iter().all(|i| matches!(i.status, Status::Done(_))), "{:?}", m.progress());
        // One result each: nothing was started again for the window.
        assert!(told.is_none() && results(&d) == 200);
        fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn files_that_come_one_by_one_make_one_work() {
        let d = temp("many");
        let files = write(&d, 40);
        let (tx, rx) = channel();
        std::thread::scope(|s| {
            for f in &files {
                let (tx, desk) = (tx.clone(), d.join("desk"));
                s.spawn(move || run_in(Some(&desk), vec![f.clone()], Goal::To(Format::Html), Duration::from_secs(60), move |_, _| tx.send(()).unwrap()));
            }
        });
        drop(tx);
        assert_eq!(rx.recv_timeout(Duration::from_secs(1)), Err(RecvTimeoutError::Disconnected));
        assert_eq!(results(&d), 40);
        assert!(take(&d.join("desk")).is_empty());
        fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn cancelled_from_the_window_it_stops() {
        let d = temp("cancel");
        let told = run_in(None, write(&d, 2000), Goal::To(Format::Html), Duration::ZERO, |m, _| m.stop());
        assert!(told.is_none() && results(&d) < 2000);
        fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn the_desk_is_shared_by_the_same_work_only_while_it_runs() {
        let d = temp("desk");
        let lock = sit(&d, &[]).unwrap().expect("first");
        let (a, b) = (d.clone(), d.join("a.md"));
        let other = std::thread::spawn(move || sit(&a, &[b]).unwrap().is_none());
        let end = Instant::now() + Duration::from_secs(10);
        let mut got = Vec::new();
        while got.is_empty() && Instant::now() < end {
            got = take(&d);
        }
        assert_eq!(got, [d.join("a.md")]);
        assert!(other.join().unwrap());
        // Left without an answer, the second one works by itself.
        let a = d.clone();
        let other = std::thread::spawn(move || sit(&a, &[a.join("b.md")]).unwrap().is_some());
        std::thread::sleep(TURN * 3);
        drop(lock);
        assert!(other.join().unwrap() && take(&d).is_empty());
        fs::remove_dir_all(d).unwrap();
    }
}
