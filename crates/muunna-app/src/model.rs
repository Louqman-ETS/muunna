//! State of the window, without any drawing.

use muunna_core::compress::{self, Compressed};
use muunna_core::{Fidelity, Format, Job, Kind, Options, common_targets, convert, default_output};
use rayon::prelude::*;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

/// What is wanted from the files.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Mode {
    #[default]
    Convert,
    Compress,
}

impl Mode {
    pub const ALL: [Mode; 2] = [Mode::Convert, Mode::Compress];

    pub fn label(self) -> &'static str {
        match self {
            Mode::Convert => crate::text::convert_to(),
            Mode::Compress => crate::text::compress(),
        }
    }

    /// On the button that starts.
    pub fn verb(self) -> &'static str {
        match self {
            Mode::Convert => crate::text::convert(),
            Mode::Compress => crate::text::compress(),
        }
    }
}

/// One job, for one file or several.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Goal {
    To(Format),
    Lighter,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Status {
    Waiting,
    Running,
    Done(Vec<PathBuf>),
    /// Made lighter: the size before and after.
    Lighter(PathBuf, u64, u64),
    /// Nothing to gain without a visible loss.
    Already,
    Skipped,
    Failed(String),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Item {
    pub id: u64,
    pub path: PathBuf,
    pub format: Option<Format>,
    pub status: Status,
}

impl Item {
    pub fn name(&self) -> String {
        self.path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
    }

    pub fn note(&self) -> String {
        match &self.status {
            Status::Waiting => match self.format {
                Some(f) => crate::text::format(f).into(),
                None => crate::text::unknown().into(),
            },
            Status::Running => crate::text::running().into(),
            Status::Done(files) => match files.as_slice() {
                [one] => one.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(),
                many => crate::text::count(many.len()),
            },
            Status::Lighter(file, before, after) => {
                format!("{} · {}", file.file_name().unwrap_or_default().to_string_lossy(), crate::text::gain(*before, *after))
            }
            Status::Already => crate::text::already().into(),
            Status::Skipped => crate::text::skipped().into(),
            Status::Failed(e) => e.clone(),
        }
    }

    /// First of the new files.
    pub fn result(&self) -> Option<&Path> {
        match &self.status {
            Status::Done(f) => f.first().map(PathBuf::as_path),
            Status::Lighter(f, ..) => Some(f),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    Started(u64),
    Finished(u64, Status),
    AllDone,
}

#[derive(Clone, Debug, Default)]
pub struct Model {
    pub items: Vec<Item>,
    pub mode: Mode,
    /// Formats offered for the current list, with how faithful each one is.
    pub choices: Vec<(Format, Fidelity)>,
    pub target: Option<Format>,
    /// `None` puts each result next to its original.
    pub folder: Option<PathBuf>,
    pub running: bool,
    cancel: Arc<AtomicBool>,
    next: u64,
    pending: Vec<PathBuf>,
}

/// A dropped folder gives its files, but never the whole disk.
const MOST: usize = 5000;

impl Model {
    pub fn new() -> Model {
        Model { folder: load_folder(), ..Default::default() }
    }

    pub fn add(&mut self, paths: impl IntoIterator<Item = PathBuf>) {
        if self.running {
            self.pending.extend(paths.into_iter().take(MOST - self.pending.len()));
            return;
        }
        let mut found = Vec::new();
        for p in paths {
            collect(&p, 0, &mut found);
        }
        if found.is_empty() {
            return;
        }
        // A finished batch makes room for the next one.
        if self.finished() {
            self.items.clear();
        }
        self.append(found);
    }

    fn append(&mut self, found: Vec<PathBuf>) {
        for path in found {
            if self.items.iter().any(|i| i.path == path) || self.items.len() >= MOST {
                continue;
            }
            self.next += 1;
            self.items.push(Item { id: self.next, format: Format::detect(&path), path, status: Status::Waiting });
        }
        self.refresh();
    }

    pub fn remove(&mut self, id: u64) {
        if !self.running {
            self.items.retain(|i| i.id != id);
            self.refresh();
        }
    }

    pub fn clear(&mut self) {
        if !self.running {
            self.items.clear();
            self.refresh();
        }
    }

    fn refresh(&mut self) {
        let from: Vec<Format> = self.items.iter().filter_map(|i| i.format).collect();
        self.choices = if from.is_empty() { Vec::new() } else { common_targets(&from) };
        // The choice of the user survives as long as it still makes sense.
        if !self.target.is_some_and(|t| self.choices.iter().any(|c| c.0 == t)) {
            self.target = self.choices.first().map(|c| c.0);
        }
    }

    pub fn choose(&mut self, target: Format) {
        if self.choices.iter().any(|c| c.0 == target) && self.target != Some(target) {
            self.target = Some(target);
            self.again();
        }
    }

    pub fn set_mode(&mut self, mode: Mode) {
        if !self.running && self.mode != mode {
            self.mode = mode;
            self.again();
        }
    }

    fn again(&mut self) {
        for i in &mut self.items {
            i.status = Status::Waiting;
        }
    }

    pub fn goal(&self) -> Option<Goal> {
        match self.mode {
            Mode::Convert => self.target.map(Goal::To),
            Mode::Compress => self.items.iter().any(|i| i.format.is_some_and(compress::offered)).then_some(Goal::Lighter),
        }
    }

    pub fn set_folder(&mut self, folder: Option<PathBuf>) {
        self.folder = folder;
        save_folder(self.folder.as_deref());
    }

    pub fn folder_name(&self) -> String {
        match &self.folder {
            None => crate::text::beside().into(),
            Some(f) => f.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| f.display().to_string()),
        }
    }

    pub fn approximate(&self) -> bool {
        self.mode == Mode::Convert && self.choices.iter().any(|c| Some(c.0) == self.target && c.1 == Fidelity::Approximate)
    }

    pub fn can_start(&self) -> bool {
        !self.running && self.goal().is_some() && self.items.iter().any(|i| i.format.is_some() && i.status == Status::Waiting)
    }

    pub fn finished(&self) -> bool {
        !self.items.is_empty() && !self.running && self.items.iter().all(|i| i.status != Status::Waiting || i.format.is_none())
    }

    /// Finished and total.
    pub fn progress(&self) -> (usize, usize) {
        let total = self.items.iter().filter(|i| i.format.is_some()).count();
        let done = self.items.iter().filter(|i| i.format.is_some() && !matches!(i.status, Status::Waiting | Status::Running)).count();
        (done, total)
    }

    pub fn summary(&self) -> String {
        let done = self.items.iter().filter(|i| i.result().is_some()).count();
        let failed = self.items.iter().filter(|i| matches!(i.status, Status::Failed(_))).count();
        if self.mode == Mode::Compress {
            let gained = self.items.iter().map(|i| if let Status::Lighter(_, b, a) = i.status { b.saturating_sub(a) } else { 0 }).sum();
            return crate::text::summary_lighter(done, gained, failed);
        }
        crate::text::summary(done, failed)
    }

    pub fn first_result(&self) -> Option<&Path> {
        self.items.iter().find_map(Item::result)
    }

    /// Starts the batch on other threads; `report` receives the events in any order.
    pub fn start(&mut self, report: impl Fn(Event) + Send + Sync + 'static) {
        let Some(goal) = self.goal().filter(|_| self.can_start()) else { return };
        self.running = true;
        self.cancel = Arc::new(AtomicBool::new(false));
        let cancel = self.cancel.clone();
        let folder = self.folder.clone();
        let work: Vec<(u64, PathBuf, Format)> =
            self.items.iter().filter(|i| i.status == Status::Waiting).filter_map(|i| Some((i.id, i.path.clone(), i.format?))).collect();
        std::thread::spawn(move || {
            let one = |(id, path, from): &(u64, PathBuf, Format)| {
                if cancel.load(Ordering::Relaxed) {
                    report(Event::Finished(*id, Status::Failed(crate::text::explain(&muunna_core::Error::Cancelled))));
                    return;
                }
                if goal == Goal::To(*from) {
                    report(Event::Finished(*id, Status::Skipped));
                    return;
                }
                report(Event::Started(*id));
                report(Event::Finished(*id, run_one(path, goal, folder.as_deref(), &cancel)));
            };
            // A video keeps the whole processor busy by itself: one after the other.
            let (videos, others): (Vec<_>, Vec<_>) = work.into_iter().partition(|w| w.2.kind() == Kind::Video);
            others.par_iter().for_each(&one);
            videos.iter().for_each(&one);
            report(Event::AllDone);
        });
    }

    pub fn stop(&self) {
        self.cancel.store(true, Ordering::Relaxed);
    }

    pub fn apply(&mut self, e: Event) {
        let mut set = |id: u64, s: Status| {
            if let Some(i) = self.items.iter_mut().find(|i| i.id == id) {
                i.status = s;
            }
        };
        match e {
            Event::Started(id) => set(id, Status::Running),
            Event::Finished(id, s) => set(id, s),
            Event::AllDone => {
                self.running = false;
                // The results just obtained stay on screen, above the files that waited.
                let mut found = Vec::new();
                for p in std::mem::take(&mut self.pending) {
                    collect(&p, 0, &mut found);
                }
                if !found.is_empty() {
                    self.append(found);
                }
            }
        }
    }
}

fn run_one(path: &Path, goal: Goal, folder: Option<&Path>, cancel: &AtomicBool) -> Status {
    let made = match goal {
        Goal::To(to) => {
            let job = Job { input: path.into(), output: default_output(path, to, folder), to, options: Options::default() };
            convert(&job, cancel).map(|o| Status::Done(o.files))
        }
        Goal::Lighter => match Format::detect(path).filter(|f| compress::offered(*f)) {
            None => return Status::Failed(crate::text::not_lighter().into()),
            Some(from) => compress::compress(path, &compress::output(path, from, crate::text::lighter_suffix(), folder), cancel).map(|r| match r {
                Compressed::Lighter { file, before, after } => Status::Lighter(file, before, after),
                Compressed::Already => Status::Already,
            }),
        },
    };
    made.unwrap_or_else(|e| Status::Failed(crate::text::explain(&e)))
}

/// Works without any window, for the right-click menu. Returns what there is to say, file by
/// file, under a title; nothing when all went as expected.
pub fn quietly(files: &[PathBuf], goal: Goal) -> Option<(&'static str, Vec<(PathBuf, String)>)> {
    let cancel = AtomicBool::new(false);
    let done: Vec<(PathBuf, Status)> = files
        .par_iter()
        .filter(|f| !matches!(goal, Goal::To(to) if Format::detect(f) == Some(to)))
        .map(|f| (f.clone(), run_one(f, goal, None, &cancel)))
        .collect();
    let failed = done.iter().any(|d| matches!(d.1, Status::Failed(_)));
    let title = match (failed, goal) {
        (true, Goal::To(_)) => crate::text::failed_title(),
        (true, Goal::Lighter) => crate::text::lighter_failed_title(),
        (false, _) => crate::text::already_title(),
    };
    let lines: Vec<(PathBuf, String)> = done
        .into_iter()
        .filter_map(|(f, s)| match s {
            Status::Failed(e) => Some((f, e)),
            Status::Already => Some((f, crate::text::already().into())),
            _ => None,
        })
        .collect();
    (!lines.is_empty()).then_some((title, lines))
}

/// Long work deserves a window, which shows how it goes.
pub fn needs_window(files: &[PathBuf], goal: Goal) -> bool {
    goal == Goal::Lighter && files.iter().any(|f| Format::from_name(f).is_some_and(|f| f.kind() == Kind::Video))
}

fn collect(p: &Path, depth: usize, out: &mut Vec<PathBuf>) {
    if out.len() >= MOST {
        return;
    }
    if !p.is_dir() {
        if p.is_file() {
            out.push(p.to_path_buf());
        }
        return;
    }
    if depth > 8 {
        return;
    }
    let mut inside: Vec<PathBuf> = std::fs::read_dir(p).into_iter().flatten().flatten().map(|e| e.path()).collect();
    inside.sort();
    for c in inside {
        let hidden = c.file_name().is_some_and(|n| n.to_string_lossy().starts_with('.'));
        if hidden || c.is_symlink() {
            continue;
        }
        if c.is_dir() || Format::from_name(&c).is_some() {
            collect(&c, depth + 1, out);
        }
    }
}

/// Folder for the settings of the app.
pub fn config_dir() -> Option<PathBuf> {
    let base = if cfg!(windows) {
        PathBuf::from(std::env::var_os("LOCALAPPDATA")?)
    } else if cfg!(target_os = "macos") {
        Path::new(&std::env::var_os("HOME")?).join("Library/Application Support")
    } else {
        Path::new(&std::env::var_os("HOME")?).join(".config")
    };
    let (new, old) = (base.join("Muunna"), base.join("Kimia"));
    // The name of the app until 0.2.1.
    if !new.exists() && old.is_dir() {
        let _ = std::fs::rename(old, &new);
    }
    Some(new)
}

fn load_folder() -> Option<PathBuf> {
    let s = std::fs::read_to_string(config_dir()?.join("folder.txt")).ok()?;
    let p = PathBuf::from(s.trim_end_matches(['\r', '\n']));
    p.is_dir().then_some(p)
}

fn save_folder(folder: Option<&Path>) {
    let Some(d) = config_dir() else { return };
    let f = d.join("folder.txt");
    // Losing this preference is harmless, so errors are ignored.
    let _ = match folder {
        Some(p) => std::fs::create_dir_all(&d).and_then(|()| std::fs::write(f, p.to_string_lossy().as_bytes())),
        None => std::fs::remove_file(f),
    };
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;

    fn temp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("muunna-test-{}-{name}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn a_batch_runs_and_reports() {
        let d = temp("batch");
        std::fs::write(d.join("a.md"), "# Bonjour\n\ntexte").unwrap();
        std::fs::write(d.join("b.html"), "<h1>Salut</h1>").unwrap();
        let mut m = Model { folder: None, ..Default::default() };
        m.add([d.clone()]);
        assert_eq!(m.items.len(), 2);
        assert_eq!(m.target, Some(Format::Pdf));
        m.choose(Format::Docx);
        assert!(m.can_start());
        let (tx, rx) = mpsc::channel();
        m.start(move |e| drop(tx.send(e)));
        m.add([d.join("missing.md")]);
        while m.running {
            m.apply(rx.recv().unwrap());
        }
        assert!(m.items.iter().all(|i| matches!(i.status, Status::Done(_))), "{:?}", m.items);
        assert!(d.join("a.docx").is_file() && d.join("b.docx").is_file());
        assert!(m.finished() && !m.can_start());
        m.add([]);
        assert_eq!(m.first_result(), Some(d.join("a.docx").as_path()));
        assert_eq!(m.target, Some(Format::Docx));
        // The originals are intact.
        assert_eq!(std::fs::read_to_string(d.join("a.md")).unwrap(), "# Bonjour\n\ntexte");
        std::fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn files_received_during_conversion_wait_for_the_next_batch() {
        let d = temp("incoming");
        let path = d.join("next.md");
        std::fs::write(&path, "Next").unwrap();
        let mut m = Model { running: true, ..Default::default() };
        m.add([path.clone()]);
        assert!(m.items.is_empty());
        m.apply(Event::AllDone);
        assert!(m.can_start());
        assert_eq!(m.items[0].path, path);
        // The results of the batch that just ended stay in the list.
        m.items[0].status = Status::Done(vec![d.join("next.pdf")]);
        m.running = true;
        let after = d.join("after.md");
        std::fs::write(&after, "After").unwrap();
        m.add([after.clone()]);
        m.apply(Event::AllDone);
        assert_eq!(m.items.iter().map(|i| &i.path).collect::<Vec<_>>(), [&path, &after]);
        assert_eq!(m.first_result(), Some(d.join("next.pdf").as_path()));
        assert!(m.can_start());
        std::fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn lighter_files_sit_beside_the_originals() {
        let d = temp("lighter");
        let big = "The same words again and again. ".repeat(3000);
        let page = muunna_core::convert(
            &Job {
                input: { std::fs::write(d.join("a.txt"), &big).unwrap(); d.join("a.txt") },
                output: d.join("a.pdf"),
                to: Format::Pdf,
                options: Options::default(),
            },
            &AtomicBool::new(false),
        );
        assert!(page.is_ok());
        let before = std::fs::read(d.join("a.pdf")).unwrap();
        let mut m = Model { folder: None, ..Default::default() };
        m.add([d.join("a.pdf"), d.join("a.txt")]);
        m.set_mode(Mode::Compress);
        assert!(m.can_start());
        let (tx, rx) = mpsc::channel();
        m.start(move |e| drop(tx.send(e)));
        while m.running {
            m.apply(rx.recv().unwrap());
        }
        assert!(matches!(m.items[0].status, Status::Lighter(..) | Status::Already), "{:?}", m.items);
        assert!(matches!(m.items[1].status, Status::Failed(_)));
        assert_eq!(std::fs::read(d.join("a.pdf")).unwrap(), before);
        std::fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn mixed_files_share_their_formats() {
        let t = common_targets(&[Format::Png, Format::Jpeg]);
        assert!(t.iter().any(|c| c.0 == Format::Png) && t.iter().any(|c| c.0 == Format::Pdf));
        assert!(common_targets(&[Format::Json, Format::Png]).is_empty());
    }
}
