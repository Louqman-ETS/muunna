//! Archives, repacked entry by entry in memory-bounded streams. Nothing is unpacked on disk,
//! so an entry named `../../x` cannot escape anywhere.

use crate::{Error, Format, MAX_ENTRY, Result, invalid};
use std::fs::File;
use std::io::{BufReader, BufWriter, Read, Write};
use std::path::Path;

/// Total decompressed size allowed for one archive.
const MAX_TOTAL: u64 = 64 << 30;

struct Entry<'a> {
    name: String,
    dir: bool,
    size: u64,
    mode: Option<u32>,
    data: &'a mut dyn Read,
}

type Sink<'a> = &'a mut dyn FnMut(Entry) -> Result<()>;

/// Keeps only the normal parts of a path.
fn clean(name: &str) -> Option<String> {
    let parts: Vec<&str> = name.split(['/', '\\']).filter(|p| !p.is_empty() && *p != "." && *p != ".." && !p.ends_with(':')).collect();
    (!parts.is_empty()).then(|| parts.join("/"))
}

fn read(path: &Path, from: Format, sink: Sink) -> Result<()> {
    let file = BufReader::with_capacity(1 << 18, File::open(path)?);
    match from {
        Format::Zip => {
            let mut z = zip::ZipArchive::new(file).map_err(invalid)?;
            for i in 0..z.len() {
                let mut e = z.by_index(i).map_err(|e| match e {
                    zip::result::ZipError::UnsupportedArchive(m) if m.contains("assword") => Error::Other("this archive is protected by a password".into()),
                    e => invalid(e),
                })?;
                if e.is_symlink() {
                    continue;
                }
                let Some(name) = clean(&e.name().map_err(invalid)?) else { continue };
                let (dir, size, mode) = (e.is_dir(), e.size(), e.unix_mode());
                sink(Entry { name, dir, size, mode, data: &mut e })?;
            }
        }
        Format::Tar | Format::TarGz => {
            let r: Box<dyn Read> = if from == Format::TarGz { Box::new(flate2::read::MultiGzDecoder::new(file)) } else { Box::new(file) };
            let mut t = tar::Archive::new(r);
            for e in t.entries().map_err(invalid)? {
                let mut e = e.map_err(invalid)?;
                let kind = e.header().entry_type();
                if !kind.is_file() && !kind.is_dir() {
                    continue;
                }
                let Some(name) = clean(&String::from_utf8_lossy(&e.path_bytes())) else { continue };
                let (dir, size, mode) = (kind.is_dir(), e.size(), e.header().mode().ok());
                sink(Entry { name, dir, size, mode, data: &mut e })?;
            }
        }
        Format::SevenZ => {
            let mut fail = None;
            let mut z = sevenz_rust2::ArchiveReader::new(file, sevenz_rust2::Password::empty()).map_err(invalid)?;
            z.for_each_entries(|e, r| {
                let Some(name) = clean(e.name()) else { return Ok(true) };
                match sink(Entry { name, dir: e.is_directory(), size: e.size(), mode: None, data: r }) {
                    Ok(()) => Ok(true),
                    Err(x) => {
                        fail = Some(x);
                        Ok(false)
                    }
                }
            })
            .map_err(invalid)?;
            if let Some(e) = fail {
                return Err(e);
            }
        }
        _ => return Err(Error::UnknownFormat),
    }
    Ok(())
}

pub fn convert(src: &Path, from: Format, out: File, to: Format, cancelled: &dyn Fn() -> bool) -> Result<()> {
    let out = BufWriter::with_capacity(1 << 18, out);
    let mut total = 0u64;
    let mut check = |size: u64| -> Result<()> {
        total = total.saturating_add(size);
        if cancelled() {
            return Err(Error::Cancelled);
        }
        if total > MAX_TOTAL { Err(Error::Other("this archive is too large once unpacked".into())) } else { Ok(()) }
    };
    match to {
        Format::Zip => {
            let mut z = zip::ZipWriter::new(out);
            read(src, from, &mut |e| {
                check(e.size)?;
                let mut o = zip::write::SimpleFileOptions::default().large_file(e.size > u32::MAX as u64);
                if let Some(m) = e.mode {
                    o = o.unix_permissions(m & 0o777);
                }
                if e.dir {
                    return z.add_directory(e.name, o).map_err(invalid);
                }
                z.start_file(e.name, o).map_err(invalid)?;
                std::io::copy(&mut e.data.take(MAX_ENTRY * 16), &mut z)?;
                Ok(())
            })?;
            z.finish().map_err(invalid)?.flush()?;
        }
        Format::Tar | Format::TarGz => {
            let w: Box<dyn Write> = if to == Format::TarGz { Box::new(flate2::write::GzEncoder::new(out, flate2::Compression::new(6))) } else { Box::new(out) };
            let mut t = tar::Builder::new(w);
            read(src, from, &mut |e| {
                check(e.size)?;
                let mut h = tar::Header::new_gnu();
                h.set_mode(e.mode.unwrap_or(if e.dir { 0o755 } else { 0o644 }) & 0o777);
                h.set_mtime(0);
                h.set_entry_type(if e.dir { tar::EntryType::Directory } else { tar::EntryType::Regular });
                h.set_size(if e.dir { 0 } else { e.size });
                let name = if e.dir { format!("{}/", e.name) } else { e.name };
                t.append_data(&mut h, name, e.data.take(if e.dir { 0 } else { e.size }))?;
                Ok(())
            })?;
            t.into_inner()?.flush()?;
        }
        Format::SevenZ => {
            let mut z = sevenz_rust2::ArchiveWriter::new(out).map_err(invalid)?;
            read(src, from, &mut |e| {
                check(e.size)?;
                if e.dir {
                    z.push_archive_entry::<&[u8]>(sevenz_rust2::ArchiveEntry::new_directory(&e.name), None).map_err(invalid)?;
                } else {
                    z.push_archive_entry(sevenz_rust2::ArchiveEntry::new_file(&e.name), Some(e.data)).map_err(invalid)?;
                }
                Ok(())
            })?;
            z.finish()?;
        }
        _ => return Err(Error::UnknownFormat),
    }
    Ok(())
}
