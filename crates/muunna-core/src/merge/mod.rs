//! Several files in one, in the order given. The originals are never touched.

mod pdf;

use crate::convert::{Job, Options, common_targets, convert, save};
use crate::external::TempDir;
use crate::{Error, Format, Kind, Result, doc::text, sheet};
use rayon::prelude::*;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

/// What these files can become together, the most faithful first. Nothing when they do not go together.
pub fn targets(from: &[Format]) -> Vec<Format> {
    let all = |f: &dyn Fn(&Format) -> bool| from.iter().all(f);
    let mut out = Vec::new();
    if from.is_empty() {
        return out;
    }
    if all(&|f| f.kind() == Kind::Sheet) {
        out.push(Format::Xlsx);
    }
    let papers: Vec<Format> = from.iter().copied().filter(|f| *f != Format::Pdf).collect();
    if papers.is_empty() || common_targets(&papers).iter().any(|t| t.0 == Format::Pdf) {
        out.push(Format::Pdf);
    }
    // Plain writing goes end to end.
    for f in [Format::Markdown, Format::Text, Format::Csv, Format::Tsv] {
        if all(&|x| *x == f) {
            out.push(f);
        }
    }
    out
}

fn stem(p: &Path) -> String {
    p.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default()
}

/// Writes `out`, or a numbered name beside it when it is taken. `step` receives the place of each file once it is read.
pub fn merge(files: &[PathBuf], to: Format, out: &Path, cancel: &AtomicBool, step: &(dyn Fn(usize) + Sync)) -> Result<PathBuf> {
    let stop = || cancel.load(Ordering::Relaxed);
    let formats: Vec<Format> = files.iter().enumerate().map(|(i, f)| Format::detect(f).ok_or_else(|| in_file(i, f, Error::UnknownFormat))).collect::<Result<_>>()?;
    if !targets(&formats).contains(&to) {
        return Err(Error::Unsupported { from: "these files", to: to.label() });
    }
    let bytes = match to {
        Format::Pdf => {
            let dir = TempDir::new()?;
            let work: Vec<(usize, &PathBuf, Format)> = files.iter().zip(&formats).enumerate().map(|(i, (f, from))| (i, f, *from)).collect();
            // All at once, but in the order of the list.
            let parts = work.into_par_iter().map(|(i, file, from)| {
                if stop() {
                    return Err(Error::Cancelled);
                }
                let data = if from == Format::Pdf {
                    std::fs::read(file).map_err(Error::from)
                } else {
                    let job = Job { input: file.clone(), output: dir.0.join(format!("{i}.pdf")), to: Format::Pdf, options: Options::default() };
                    convert(&job, cancel).and_then(|o| Ok(crate::compress::pdf::tidy(std::fs::read(&o.files[0])?, &stop)))
                };
                let data = data.map_err(|e| in_file(i, file, e))?;
                step(i);
                Ok(pdf::Part { name: stem(file), file, data })
            });
            let parts = parts.collect::<Result<Vec<_>>>()?;
            pdf::merge(parts, &stop)?
        }
        Format::Xlsx => {
            let mut sheets = Vec::new();
            for (i, (file, from)) in files.iter().zip(&formats).enumerate() {
                if stop() {
                    return Err(Error::Cancelled);
                }
                let mut read = sheet::read(file, *from).map_err(|e| in_file(i, file, e))?;
                match read.len() {
                    1 => read[0].name = stem(file),
                    _ => read.iter_mut().for_each(|s| s.name = format!("{} {}", stem(file), s.name)),
                }
                sheets.append(&mut read);
                step(i);
            }
            sheet::write_xlsx(&sheets)?
        }
        Format::Csv | Format::Tsv => {
            let mut whole: Option<sheet::Sheet> = None;
            for (i, file) in files.iter().enumerate() {
                if stop() {
                    return Err(Error::Cancelled);
                }
                let one = sheet::read(file, to).map_err(|e| in_file(i, file, e))?.remove(0);
                match &mut whole {
                    None => whole = Some(one),
                    Some(w) => {
                        // The same titles again are not a row.
                        let again = sheet::header(&one.rows) && one.rows.first() == w.rows.first();
                        w.rows.extend(one.rows.into_iter().skip(again as usize));
                    }
                }
                step(i);
            }
            sheet::write_csv(&whole.ok_or(Error::NoTable)?, to)?
        }
        _ => {
            let mut whole = String::new();
            for (i, file) in files.iter().enumerate() {
                let text = text::decode(&std::fs::read(file).map_err(|e| in_file(i, file, e.into()))?);
                if i > 0 {
                    whole.truncate(whole.trim_end().len());
                    whole.push_str("\n\n");
                }
                whole.push_str(&text);
                step(i);
            }
            whole.into_bytes()
        }
    };
    if stop() {
        return Err(Error::Cancelled);
    }
    save(out, &bytes)
}

/// Says which file is the trouble.
fn in_file(at: usize, file: &Path, e: Error) -> Error {
    match e {
        Error::Cancelled | Error::InFile { .. } => e,
        e => Error::InFile { at, name: file.file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default(), source: Box::new(e) },
    }
}
