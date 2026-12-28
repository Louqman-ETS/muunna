//! Hands files over to a window that is already open.
//!
//! File Explorer starts one process per selected file. The first one opens the window; the others
//! leave their paths in a private folder that the window reads.

use crate::model::Mode;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};

fn dir() -> Option<PathBuf> {
    Some(crate::model::config_dir()?.join("inbox"))
}

/// First line of a list meant to be compressed; no path looks like it.
const COMPRESS: &str = "?compress";

pub fn send(files: &[PathBuf], mode: Mode) -> std::io::Result<()> {
    static N: AtomicU32 = AtomicU32::new(0);
    let d = dir().ok_or(std::io::ErrorKind::NotFound)?;
    std::fs::create_dir_all(&d)?;
    let name = format!("{}-{}", std::process::id(), N.fetch_add(1, Ordering::Relaxed));
    let head = if mode == Mode::Compress { format!("{COMPRESS}\n") } else { String::new() };
    let text = head + &files.iter().map(|f| format!("{}\n", f.display())).collect::<String>();
    // Renamed once complete, so that the reader never sees half a list.
    let tmp = d.join(format!("{name}.tmp"));
    std::fs::write(&tmp, text)?;
    std::fs::rename(tmp, d.join(format!("{name}.txt")))
}

/// The files, and what to do with them if the sender said it.
pub fn receive() -> (Vec<PathBuf>, Option<Mode>) {
    let mut out = Vec::new();
    let mut mode = None;
    let Some(d) = dir() else { return (out, mode) };
    let mut lists: Vec<PathBuf> =
        std::fs::read_dir(d).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|e| e == "txt")).collect();
    lists.sort();
    for l in lists {
        if let Ok(s) = std::fs::read_to_string(&l) {
            if s.lines().next() == Some(COMPRESS) {
                mode = Some(Mode::Compress);
            }
            out.extend(s.lines().filter(|l| *l != COMPRESS).map(PathBuf::from));
        }
        let _ = std::fs::remove_file(l);
    }
    (out, mode)
}
