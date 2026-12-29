//! Word, Excel, PowerPoint, OpenDocument and EPUB: a set of files in a ZIP. The pictures are
//! measured one by one; text and layout keep every byte and are only packed better.

use super::images;
use crate::{Error, MAX_ENTRY, Result, invalid};
use rayon::prelude::*;
use std::collections::{HashMap, HashSet};
use std::io::{Cursor, Read};

type Stop<'a> = &'a (dyn Fn() -> bool + Sync);

struct Entry {
    name: String,
    date: (u16, u16),
    folder: bool,
    data: Vec<u8>,
}

pub fn compress(file: &[u8], stop: Stop) -> Result<Option<Vec<u8>>> {
    rebuild(file, stop, 0)
}

fn rebuild(file: &[u8], stop: Stop, depth: u8) -> Result<Option<Vec<u8>>> {
    let mut entries = read(file)?;
    if entries.iter().any(|e| e.name.starts_with("_xmlsignatures/") || e.name.eq_ignore_ascii_case("META-INF/documentsignatures.xml")) {
        return Err(Error::Signed);
    }
    let names: HashSet<String> = entries.iter().map(|e| e.name.to_lowercase()).collect();
    let ooxml = names.contains("[content_types].xml");

    let changes: Vec<(usize, Vec<u8>, Option<String>)> = entries
        .par_iter()
        .enumerate()
        .filter_map(|(i, e)| {
            if stop() {
                return None;
            }
            let better = |b: Vec<u8>| (b.len() < e.data.len()).then_some(b);
            match extension(&e.name).as_str() {
                "jpg" | "jpeg" | "jpe" | "jfif" => images::photo(&e.data, stop).ok().flatten().and_then(better).map(|b| (i, b, None)),
                "png" => {
                    let small = images::png(&e.data, stop).ok().and_then(better);
                    // A photo kept as PNG is several times heavier than it has to be.
                    if ooxml {
                        let name = format!("{}.jpeg", &e.name[..e.name.len() - 4]);
                        let least = small.as_ref().map_or(e.data.len(), Vec::len);
                        let file = |n: &str| n.rsplit('/').next().unwrap_or(n).to_lowercase();
                        let alone = entries.iter().filter(|o| matches!(file(&o.name), n if n == file(&e.name) || n == file(&name))).count() == 1;
                        if alone
                            && least > 50_000
                            && let Some(photo) = images::png_as_photo(&e.data, stop)
                            && photo.len() * 100 < least * 60
                        {
                            return Some((i, photo, Some(name)));
                        }
                    }
                    small.map(|b| (i, b, None))
                }
                "docx" | "xlsx" | "pptx" | "xlsm" if depth == 0 => {
                    rebuild(&e.data, stop, depth + 1).ok().flatten().and_then(better).map(|b| (i, b, None))
                }
                _ => None,
            }
        })
        .collect();
    if stop() {
        return Err(Error::Cancelled);
    }

    let mut renamed: HashMap<String, String> = HashMap::new();
    for (i, data, name) in changes {
        let e = &mut entries[i];
        e.data = data;
        if let Some(n) = name {
            renamed.insert(std::mem::replace(&mut e.name, n.clone()), n);
        }
    }
    if !renamed.is_empty() {
        follow(&mut entries, &renamed)?;
    }
    write(&entries).map(Some)
}

fn extension(name: &str) -> String {
    name.rsplit(['/', '.']).next().unwrap_or("").to_lowercase()
}

/// Tells the parts that show these pictures, and the list of types, about the new names.
fn follow(entries: &mut [Entry], renamed: &HashMap<String, String>) -> Result<()> {
    let last = |n: &str| n.rsplit('/').next().unwrap_or(n).to_string();
    for e in entries.iter_mut() {
        let types = e.name.eq_ignore_ascii_case("[Content_Types].xml");
        if !types && extension(&e.name) != "rels" {
            continue;
        }
        let mut text = String::from_utf8(std::mem::take(&mut e.data)).map_err(invalid)?;
        for (old, new) in renamed {
            if types {
                text = text.replace(&format!("\"/{old}\""), &format!("\"/{new}\""));
                continue;
            }
            // The path before the name depends on the part; names alone are unique in a folder.
            for quote in ['"', '\''] {
                for before in ['/', quote] {
                    text = text.replace(&format!("{before}{}{quote}", last(old)), &format!("{before}{}{quote}", last(new)));
                }
            }
        }
        if types && !text.to_lowercase().contains("extension=\"jpeg\"") {
            let at = text.find("<Types").and_then(|p| text[p..].find('>').map(|q| p + q + 1)).ok_or_else(|| invalid("content types"))?;
            text.insert_str(at, "<Default Extension=\"jpeg\" ContentType=\"image/jpeg\"/>");
        }
        e.data = text.into_bytes();
    }
    Ok(())
}

fn read(file: &[u8]) -> Result<Vec<Entry>> {
    let mut zip = zip::ZipArchive::new(Cursor::new(file)).map_err(invalid)?;
    let mut out = Vec::with_capacity(zip.len());
    let mut total = 0u64;
    for i in 0..zip.len() {
        let mut f = zip.by_index(i).map_err(invalid)?;
        if f.encrypted() {
            return Err(Error::Encrypted);
        }
        let mut data = Vec::new();
        (&mut f).take(MAX_ENTRY + 1).read_to_end(&mut data).map_err(invalid)?;
        total += data.len() as u64;
        if data.len() as u64 > MAX_ENTRY || total > 4 * MAX_ENTRY {
            return Err(invalid("too large"));
        }
        let date = f.last_modified().map_or((0, 0x21), |d| (d.timepart(), d.datepart()));
        out.push(Entry { name: f.name().map_err(invalid)?.into_owned(), date, folder: f.is_dir(), data });
    }
    let mut names = HashSet::new();
    if out.iter().any(|e| !names.insert(&e.name)) {
        return Err(invalid("the same part twice"));
    }
    Ok(out)
}

/// A plain ZIP, the parts in their first order (EPUB and OpenDocument want theirs first).
fn write(entries: &[Entry]) -> Result<Vec<u8>> {
    if entries.len() > 65_000 {
        return Err(invalid("too many parts"));
    }
    let packed: Vec<(u16, u32, Vec<u8>)> = entries
        .par_iter()
        .map(|e| {
            let crc = libdeflater::crc32(&e.data);
            if e.folder || e.name == "mimetype" || e.data.is_empty() {
                return (0, crc, Vec::new());
            }
            let level = if e.data.len() < 8 << 20 { 12 } else { 9 };
            let mut c = libdeflater::Compressor::new(libdeflater::CompressionLvl::new(level).unwrap_or_default());
            let mut b = vec![0; c.deflate_compress_bound(e.data.len())];
            let n = c.deflate_compress(&e.data, &mut b).unwrap_or(usize::MAX);
            if n >= e.data.len() {
                return (0, crc, Vec::new());
            }
            b.truncate(n);
            (8, crc, b)
        })
        .collect();
    let mut out = Vec::new();
    let mut list = Vec::new();
    for (e, (method, crc, small)) in entries.iter().zip(&packed) {
        let body = if *method == 8 { small } else { &e.data };
        let at = u32::try_from(out.len()).map_err(invalid)?;
        let flags: u16 = if e.name.is_ascii() { 0 } else { 0x800 };
        let mut head = Vec::new();
        for v in [20, flags, *method, e.date.0, e.date.1] {
            head.extend_from_slice(&v.to_le_bytes());
        }
        for v in [*crc, u32::try_from(body.len()).map_err(invalid)?, u32::try_from(e.data.len()).map_err(invalid)?] {
            head.extend_from_slice(&v.to_le_bytes());
        }
        head.extend_from_slice(&(e.name.len() as u16).to_le_bytes());
        head.extend_from_slice(&[0, 0]);
        out.extend_from_slice(b"PK\x03\x04");
        out.extend_from_slice(&head);
        out.extend_from_slice(e.name.as_bytes());
        out.extend_from_slice(body);
        list.extend_from_slice(b"PK\x01\x02\x14\0");
        list.extend_from_slice(&head);
        list.extend_from_slice(&[0; 6]);
        list.extend_from_slice(&(if e.folder { 0x10u32 } else { 0 }).to_le_bytes());
        list.extend_from_slice(&at.to_le_bytes());
        list.extend_from_slice(e.name.as_bytes());
    }
    let at = u32::try_from(out.len()).map_err(invalid)?;
    out.extend_from_slice(&list);
    out.extend_from_slice(b"PK\x05\x06\0\0\0\0");
    for _ in 0..2 {
        out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
    }
    out.extend_from_slice(&(list.len() as u32).to_le_bytes());
    out.extend_from_slice(&at.to_le_bytes());
    out.extend_from_slice(&[0, 0]);
    Ok(out)
}
