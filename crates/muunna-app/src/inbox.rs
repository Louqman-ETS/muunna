//! Hands files over to a window that is already open.
//!
//! File Explorer starts one process per selected file. The first one opens the window; the others
//! leave their paths in a private folder that the window reads.

use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};

fn dir() -> Option<PathBuf> {
    Some(crate::model::config_dir()?.join("inbox"))
}

pub fn send(files: &[PathBuf]) -> std::io::Result<()> {
    static N: AtomicU32 = AtomicU32::new(0);
    let d = dir().ok_or(std::io::ErrorKind::NotFound)?;
    std::fs::create_dir_all(&d)?;
    let name = format!("{}-{}", std::process::id(), N.fetch_add(1, Ordering::Relaxed));
    let text: String = files.iter().map(|f| format!("{}\n", f.display())).collect();
    // Renamed once complete, so that the reader never sees half a list.
    let tmp = d.join(format!("{name}.tmp"));
    std::fs::write(&tmp, text)?;
    std::fs::rename(tmp, d.join(format!("{name}.txt")))
}

pub fn receive() -> Vec<PathBuf> {
    let mut out = Vec::new();
    let Some(d) = dir() else { return out };
    let mut lists: Vec<PathBuf> =
        std::fs::read_dir(d).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|e| e == "txt")).collect();
    lists.sort();
    for l in lists {
        if let Ok(s) = std::fs::read_to_string(&l) {
            out.extend(s.lines().map(PathBuf::from));
        }
        let _ = std::fs::remove_file(l);
    }
    out
}
