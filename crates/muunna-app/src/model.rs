//! State of the window, without any drawing.

use crate::ffmpeg::{Setup, Trouble};
use muunna_core::compress::{self, Compressed};
use muunna_core::{Error, Fidelity, Format, Job, Kind, Options, common_targets, convert, default_output, external, merge};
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
    /// All of them in one file, in the order of the list.
    Merge,
}

impl Mode {
    pub const ALL: [Mode; 3] = [Mode::Convert, Mode::Compress, Mode::Merge];

    pub fn label(self) -> &'static str {
        match self {
            Mode::Convert => crate::text::convert_to(),
            Mode::Compress => crate::text::compress(),
            Mode::Merge => crate::text::merge_in(),
        }
    }

    /// On the button that starts.
    pub fn verb(self) -> &'static str {
        match self {
            Mode::Convert => crate::text::convert(),
            Mode::Compress => crate::text::compress(),
            Mode::Merge => crate::text::merge(),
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
    /// Read, and waiting for the others to be merged.
    Ready,
    Skipped,
    /// Nothing else on this computer can do it: tried again once FFmpeg is there.
    NeedsFfmpeg,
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
            Status::Ready => crate::text::read().into(),
            Status::Skipped => crate::text::skipped().into(),
            Status::NeedsFfmpeg => crate::text::explain(&Error::MissingTool("FFmpeg")),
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
    /// The one file made from all, or the reason why not, with the file that is the trouble.
    Merged(std::result::Result<PathBuf, (Option<u64>, String)>),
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
    /// The installation of FFmpeg, which goes on beside the rest.
    pub setup: Setup,
    setup_cancel: Arc<AtomicBool>,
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

    /// Files sent by the right-click menu, with what was chosen there.
    pub fn receive(&mut self, files: Vec<PathBuf>, mode: Option<Mode>) {
        self.add(files);
        let Some(mode) = mode else { return };
        self.set_mode(mode);
        // The menu gives them in no useful order, sometimes one by one.
        if mode == Mode::Merge && !self.running && self.items.iter().all(|i| i.status == Status::Waiting) {
            self.items.sort_by_cached_key(|i| natural(&i.name()));
        }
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
        self.choices = match self.mode {
            _ if from.is_empty() => Vec::new(),
            // One unknown file, and the whole would not be what the list shows.
            Mode::Merge if from.len() < self.items.len() => Vec::new(),
            Mode::Merge => merge::targets(&from).into_iter().map(|f| (f, Fidelity::Faithful)).collect(),
            _ => common_targets(&from),
        };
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
            // Each mode starts from its own best choice.
            self.target = None;
            self.refresh();
        }
    }

    /// Moves a file up or down the list.
    pub fn shift(&mut self, id: u64, by: isize) {
        let Some(at) = self.items.iter().position(|i| i.id == id) else { return };
        if let Some(to) = at.checked_add_signed(by).filter(|t| *t < self.items.len()) {
            self.place(at, to);
        }
    }

    /// Moves the file at `from` so that it is at `to`.
    pub fn place(&mut self, from: usize, to: usize) {
        if !self.running && from != to && from < self.items.len() && to < self.items.len() {
            let i = self.items.remove(from);
            self.items.insert(to, i);
            self.again();
        }
    }

    /// The whole order at once, after a move with the mouse.
    pub fn arrange(&mut self, ids: &[u64]) {
        if !self.running && ids.len() == self.items.len() && !self.items.iter().map(|i| i.id).eq(ids.iter().copied()) {
            let place = |i: &Item| ids.iter().position(|d| *d == i.id);
            self.items.sort_by_key(place);
            self.again();
        }
    }

    /// Name proposed for the merged file, beside the first one or in the folder chosen before.
    pub fn merged_name(&self) -> Option<PathBuf> {
        let to = self.target.filter(|_| self.mode == Mode::Merge)?;
        let first = &self.items.first()?.path;
        let dir = self.folder.clone().or_else(|| first.parent().map(Path::to_path_buf))?;
        Some(dir.join(format!("{}.{}", crate::text::merged_name(), to.ext())))
    }

    fn again(&mut self) {
        for i in &mut self.items {
            i.status = Status::Waiting;
        }
    }

    /// Whether nothing but FFmpeg can do what is wanted from this file.
    fn wants_ffmpeg(&self, i: &Item) -> bool {
        match (&i.status, i.format) {
            (Status::NeedsFfmpeg, _) => true,
            (Status::Waiting, Some(f)) => match self.mode {
                Mode::Convert => matches!(f.kind(), Kind::Audio | Kind::Video),
                Mode::Compress => compress::result(f).is_some() && !compress::offered(f),
                Mode::Merge => false,
            },
            _ => false,
        }
    }

    /// Place of the first file that needs FFmpeg, when it is missing: the explanation goes there.
    pub fn ffmpeg_row(&self) -> Option<usize> {
        if external::ffmpeg().is_some() {
            return None;
        }
        self.items.iter().position(|i| self.wants_ffmpeg(i))
    }

    /// Under the name of a file in the list.
    pub fn note(&self, i: &Item) -> String {
        if i.status == Status::Waiting && self.wants_ffmpeg(i) && external::ffmpeg().is_none() {
            return format!("{} · {}", i.note(), crate::text::needs_ffmpeg());
        }
        i.note()
    }

    /// The user wants FFmpeg installed. Gives what `ffmpeg::install` watches, unless it is at work already.
    pub fn begin_setup(&mut self) -> Option<Arc<AtomicBool>> {
        if self.setup == Setup::Installing {
            return None;
        }
        self.setup = Setup::Installing;
        self.setup_cancel = Arc::default();
        Some(self.setup_cancel.clone())
    }

    pub fn stop_setup(&self) {
        self.setup_cancel.store(true, Ordering::Relaxed);
    }

    /// The files stay as they are, and those that waited for FFmpeg can go once it is there.
    pub fn end_setup(&mut self, r: std::result::Result<(), Trouble>) {
        self.setup = match r {
            Ok(()) => {
                self.items.iter_mut().filter(|i| i.status == Status::NeedsFfmpeg).for_each(|i| i.status = Status::Waiting);
                self.refresh();
                Setup::Offered
            }
            Err(t) => Setup::Failed(t),
        };
    }

    /// Installed meanwhile without a word, it opens formats that were not there before.
    pub fn catch_up(&mut self) {
        if !self.running && self.choices.is_empty() && !self.items.is_empty() {
            self.refresh();
        }
    }

    /// The user has installed it by hand, or says so.
    pub fn look_for_ffmpeg(&mut self) {
        self.end_setup(external::ffmpeg().map(drop).ok_or(Trouble::NotFound));
    }

    pub fn goal(&self) -> Option<Goal> {
        match self.mode {
            Mode::Convert => self.target.map(Goal::To),
            Mode::Merge => None,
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
        if self.mode == Mode::Merge {
            return !self.running && self.target.is_some() && self.items.len() > 1 && !self.finished();
        }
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
        let failed = self.items.iter().filter(|i| matches!(i.status, Status::Failed(_) | Status::NeedsFfmpeg)).count();
        if self.mode == Mode::Compress {
            let gained = self.items.iter().map(|i| if let Status::Lighter(_, b, a) = i.status { b.saturating_sub(a) } else { 0 }).sum();
            return crate::text::summary_lighter(done, gained, failed);
        }
        match self.first_result().filter(|_| self.mode == Mode::Merge) {
            Some(f) => crate::text::summary_merged(done, &f.file_name().unwrap_or_default().to_string_lossy()),
            None => crate::text::summary(done, failed),
        }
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

    /// Makes one file of the whole list, in its order.
    pub fn merge(&mut self, out: PathBuf, report: impl Fn(Event) + Send + Sync + 'static) {
        let Some(to) = self.target.filter(|_| self.mode == Mode::Merge && self.can_start()) else { return };
        // A name typed without its extension.
        let out = if Format::from_name(&out) == Some(to) { out } else { PathBuf::from(format!("{}.{}", out.display(), to.ext())) };
        self.running = true;
        self.again();
        self.cancel = Arc::new(AtomicBool::new(false));
        let cancel = self.cancel.clone();
        let work: Vec<(u64, PathBuf)> = self.items.iter().map(|i| (i.id, i.path.clone())).collect();
        std::thread::spawn(move || {
            let files: Vec<PathBuf> = work.iter().map(|w| w.1.clone()).collect();
            work.iter().for_each(|w| report(Event::Started(w.0)));
            let step = |n: usize| report(Event::Finished(work[n].0, Status::Ready));
            let made = merge::merge(&files, to, &out, &cancel, &step).map_err(|e| match &e {
                Error::InFile { at, source, .. } => (work.get(*at).map(|w| w.0), crate::text::explain(source)),
                e => (None, crate::text::explain(e)),
            });
            report(Event::Merged(made));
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
            Event::Merged(Ok(file)) => self.items.iter_mut().for_each(|i| i.status = Status::Done(vec![file.clone()])),
            Event::Merged(Err((id, why))) => {
                // Without a culprit, the first line says it.
                let id = id.or(self.items.first().map(|i| i.id));
                for i in &mut self.items {
                    i.status = if Some(i.id) == id { Status::Failed(why.clone()) } else { Status::Waiting };
                }
            }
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
            None if Format::detect(path).and_then(compress::result).is_some() => return Status::NeedsFfmpeg,
            None => return Status::Failed(crate::text::not_lighter().into()),
            Some(from) => compress::compress(path, &compress::output(path, from, crate::text::lighter_suffix(), folder), cancel).map(|r| match r {
                Compressed::Lighter { file, before, after } => Status::Lighter(file, before, after),
                Compressed::Already => Status::Already,
            }),
        },
    };
    made.unwrap_or_else(|e| match e {
        Error::MissingTool("FFmpeg") => Status::NeedsFfmpeg,
        e => Status::Failed(crate::text::explain(&e)),
    })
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
    let failed = done.iter().any(|d| matches!(d.1, Status::Failed(_) | Status::NeedsFfmpeg));
    let title = match (failed, goal) {
        (true, Goal::To(_)) => crate::text::failed_title(),
        (true, Goal::Lighter) => crate::text::lighter_failed_title(),
        (false, _) => crate::text::already_title(),
    };
    let lines: Vec<(PathBuf, String)> = done
        .into_iter()
        .filter_map(|(f, s)| match s {
            Status::Failed(e) => Some((f, e)),
            Status::NeedsFfmpeg => Some((f, crate::text::explain(&Error::MissingTool("FFmpeg")))),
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

/// Puts `page 2` before `page 10`, like the file managers.
fn natural(name: &str) -> Vec<(u64, String)> {
    let mut out = vec![(0u64, String::new())];
    let mut digits = false;
    for c in name.to_lowercase().chars() {
        match c.to_digit(10) {
            Some(d) => {
                if !digits {
                    out.push((0, String::new()));
                }
                let last = out.last_mut().expect("never empty");
                last.0 = last.0.saturating_mul(10).saturating_add(d as u64);
            }
            None => out.last_mut().expect("never empty").1.push(c),
        }
        digits = c.is_ascii_digit();
    }
    out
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
    fn files_are_merged_in_the_order_of_the_list() {
        let d = temp("merge");
        for (n, t) in [("a.txt", "one"), ("b.txt", "two"), ("c.txt", "three")] {
            std::fs::write(d.join(n), t).unwrap();
        }
        let mut m = Model::default();
        m.add([d.join("a.txt")]);
        m.set_mode(Mode::Merge);
        assert!(!m.can_start());
        m.add([d.join("b.txt"), d.join("c.txt")]);
        assert_eq!(m.choices.iter().map(|c| c.0).collect::<Vec<_>>(), [Format::Pdf, Format::Text]);
        m.choose(Format::Text);
        let ids: Vec<u64> = m.items.iter().map(|i| i.id).collect();
        m.shift(ids[2], -1);
        m.shift(ids[0], -1);
        assert_eq!(m.items.iter().map(|i| i.id).collect::<Vec<_>>(), [ids[0], ids[2], ids[1]]);
        m.arrange(&[ids[2], ids[0], ids[1]]);
        assert_eq!(m.merged_name().unwrap().parent(), Some(d.as_path()));
        let run = |m: &mut Model| {
            let (tx, rx) = mpsc::channel();
            m.merge(d.join("whole.txt"), move |e| drop(tx.send(e)));
            while m.running {
                m.apply(rx.recv().unwrap());
            }
        };
        run(&mut m);
        assert_eq!(std::fs::read_to_string(d.join("whole.txt")).unwrap(), "three\n\none\n\ntwo");
        assert!(m.finished() && !m.can_start());
        assert_eq!(m.first_result(), Some(d.join("whole.txt").as_path()));
        // Another order can be tried at once, and a file that is gone is named.
        m.shift(ids[0], 1);
        assert!(m.can_start());
        std::fs::remove_file(d.join("b.txt")).unwrap();
        run(&mut m);
        assert!(matches!(m.items[1].status, Status::Failed(_)) && m.items[0].status == Status::Waiting, "{:?}", m.items);
        assert!(m.can_start() && !d.join("whole (2).txt").exists());
        std::fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn files_wait_for_ffmpeg_and_go_once_it_is_there() {
        let d = temp("ffmpeg");
        for n in ["a.png", "film.webm", "film.mp4", "son.mp3"] {
            std::fs::write(d.join(n), "").unwrap();
        }
        let mut m = Model::default();
        m.add([d.join("a.png"), d.join("film.webm"), d.join("film.mp4"), d.join("son.mp3")]);
        let wants = |m: &Model| m.items.iter().map(|i| m.wants_ffmpeg(i)).collect::<Vec<_>>();
        assert_eq!(wants(&m), [false, true, true, true]);
        m.set_mode(Mode::Merge);
        assert_eq!(wants(&m), [false; 4]);
        // Windows and macOS make an MP4 lighter by themselves, and nobody a WebM.
        m.set_mode(Mode::Compress);
        let alone = compress::offered(Format::Mp4);
        assert_eq!(wants(&m), [false, false, !alone, false]);
        m.items[2].status = Status::NeedsFfmpeg;
        assert!(m.wants_ffmpeg(&m.items[2]));
        // One installation at a time, which leaves the list as it was when it fails.
        let before = m.items.clone();
        let cancel = m.begin_setup().unwrap();
        assert!(m.begin_setup().is_none() && m.setup == Setup::Installing);
        m.stop_setup();
        assert!(cancel.load(Ordering::Relaxed));
        m.end_setup(Err(Trouble::Cancelled));
        assert_eq!((&m.items, &m.setup), (&before, &Setup::Failed(Trouble::Cancelled)));
        assert!(!m.begin_setup().unwrap().load(Ordering::Relaxed));
        m.end_setup(Ok(()));
        assert_eq!((&m.items[2].status, &m.setup), (&Status::Waiting, &Setup::Offered));
        assert_eq!(m.ffmpeg_row().is_some(), external::ffmpeg().is_none() && !alone);
        std::fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn names_sort_like_in_the_file_manager() {
        let mut names = ["page 10.pdf", "Page 2.pdf", "annexe.pdf", "page 1.pdf", "1.pdf", "page.pdf"];
        names.sort_by_cached_key(|n| natural(n));
        assert_eq!(names, ["1.pdf", "annexe.pdf", "page 1.pdf", "Page 2.pdf", "page 10.pdf", "page.pdf"]);
    }

    #[test]
    fn mixed_files_share_their_formats() {
        let t = common_targets(&[Format::Png, Format::Jpeg]);
        assert!(t.iter().any(|c| c.0 == Format::Png) && t.iter().any(|c| c.0 == Format::Pdf));
        assert!(common_targets(&[Format::Json, Format::Png]).is_empty());
    }
}
