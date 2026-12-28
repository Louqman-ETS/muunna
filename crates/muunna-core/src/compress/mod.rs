//! Makes files lighter while keeping what the eye sees and the ear hears.
//!
//! The original is never touched, and a result that is not lighter is never written.

pub mod audio;
pub mod images;
mod jpeg;
pub mod office;
pub mod pdf;
pub mod video;

use crate::convert::{Pending, save};
use crate::{Error, Format, Kind, Result};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

pub enum Compressed {
    /// The new file, with the sizes before and after.
    Lighter { file: PathBuf, before: u64, after: u64 },
    /// Nothing left to gain without a visible loss.
    Already,
}

/// Format of the lighter file, for the types that have one.
pub fn result(from: Format) -> Option<Format> {
    Some(match from {
        Format::Jpeg | Format::Png | Format::Webp | Format::Pdf => from,
        Format::Docx | Format::Xlsx | Format::Pptx | Format::Odt | Format::Ods | Format::Odp | Format::Epub => from,
        Format::Wav | Format::Aiff => Format::Flac,
        Format::Mp4 | Format::Mov | Format::Mkv => from,
        Format::Avi => Format::Mp4,
        Format::Bmp | Format::Tga | Format::Ppm => Format::Png,
        _ => return None,
    })
}

/// Whether this computer can make such a file lighter.
pub fn offered(from: Format) -> bool {
    result(from).is_some() && (from.kind() != Kind::Video || crate::external::ffmpeg().is_some())
}

/// Name of the result: the one of the original, then `suffix`.
pub fn output(input: &Path, from: Format, suffix: &str, dir: Option<&Path>) -> PathBuf {
    let stem = input.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let to = result(from).unwrap_or(from);
    let ext = match input.extension() {
        Some(e) if to == from => e.to_string_lossy().into_owned(),
        _ => to.ext().to_string(),
    };
    dir.or(input.parent()).unwrap_or(Path::new("")).join(format!("{stem}{suffix}.{ext}"))
}

pub fn compress(input: &Path, output: &Path, cancel: &AtomicBool) -> Result<Compressed> {
    let run = std::panic::AssertUnwindSafe(|| run(input, output, cancel));
    std::panic::catch_unwind(run).unwrap_or_else(|_| Err(Error::Invalid("unexpected content".into())))
}

fn run(input: &Path, output: &Path, cancel: &AtomicBool) -> Result<Compressed> {
    let from = Format::detect(input).ok_or(Error::UnknownFormat)?;
    let before = std::fs::metadata(input)?.len();
    let stop = || cancel.load(Ordering::Relaxed);
    if from.kind() == Kind::Video {
        let p = Pending::new(output)?;
        let mut engine = video::Ffmpeg::new(input, result(from).unwrap_or(from), &stop)?;
        if !video::run(&mut engine, &p.tmp, &stop)? {
            return Ok(Compressed::Already);
        }
        let after = std::fs::metadata(&p.tmp)?.len();
        if after * 100 >= before * 98 {
            return Ok(Compressed::Already);
        }
        return Ok(Compressed::Lighter { file: dated(input, p.commit()?), before, after });
    }
    let made = match from {
        Format::Wav | Format::Aiff => audio::lossless(&std::fs::read(input)?, from, &stop)?,
        Format::Pdf => pdf::compress(&std::fs::read(input)?, &stop)?,
        Format::Docx | Format::Xlsx | Format::Pptx | Format::Odt | Format::Ods | Format::Odp | Format::Epub => {
            office::compress(&std::fs::read(input)?, &stop)?
        }
        _ => images::compress(input, from, &stop)?,
    };
    if stop() {
        return Err(Error::Cancelled);
    }
    match made {
        // Less than 2 % is no gain anyone would notice.
        Some(b) if (b.len() as u64) * 100 < before * 98 => {
            Ok(Compressed::Lighter { file: dated(input, save(output, &b)?), before, after: b.len() as u64 })
        }
        _ => Ok(Compressed::Already),
    }
}

/// Photos and videos are often sorted by the date of the file: the new one keeps it.
fn dated(input: &Path, file: PathBuf) -> PathBuf {
    if let Ok(t) = std::fs::metadata(input).and_then(|m| m.modified())
        && let Ok(f) = std::fs::File::options().write(true).open(&file)
    {
        let _ = f.set_modified(t);
    }
    file
}
