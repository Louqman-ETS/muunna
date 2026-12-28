//! PDF: pictures measured one by one, everything else packed better without any loss.

use super::{images, jpeg};
use crate::{Error, Result, invalid, pdf};
use lopdf::{Dictionary, Document, Object, ObjectId, SaveOptions, Stream};
use rayon::prelude::*;
use std::collections::{HashMap, HashSet};
use std::sync::Mutex;

type Stop<'a> = &'a (dyn Fn() -> bool + Sync);

/// Larger streams than this are left as they are.
const LARGEST: usize = 1 << 30;

pub fn compress(data: &[u8], stop: Stop) -> Result<Option<Vec<u8>>> {
    let before = pdf::open(data.to_vec())?;
    let doc = Document::load_mem(data).map_err(invalid)?;
    if doc.is_encrypted() || doc.was_encrypted() {
        return Err(Error::Encrypted);
    }
    if signed(&doc) {
        return Err(Error::Signed);
    }
    // A page tree one of the two readers has to guess is better left alone.
    let count = before.pages().len();
    if count == 0 || doc.get_pages().len() != count {
        return Ok(None);
    }
    // First with the pictures; if a page came out different, without touching them.
    for pictures in [true, false] {
        let made = rebuild(doc.clone(), pictures, stop)?;
        if stop() {
            return Err(Error::Cancelled);
        }
        if made.len() >= data.len() {
            continue;
        }
        if same_pages(&before, &made, stop)? {
            return Ok(Some(made));
        }
    }
    Ok(None)
}

fn signed(doc: &Document) -> bool {
    doc.objects.values().any(|o| {
        let Ok(d) = o.as_dict() else { return false };
        d.has(b"ByteRange") || (d.get(b"FT").and_then(Object::as_name).is_ok_and(|n| n == b"Sig") && d.has(b"V"))
    })
}

fn rebuild(mut doc: Document, pictures: bool, stop: Stop) -> Result<Vec<u8>> {
    // Masks say what shows through: their exact values matter.
    let mut masks = HashSet::new();
    for o in doc.objects.values() {
        if let Object::Stream(s) = o {
            for key in [&b"SMask"[..], b"Mask"] {
                if let Ok(Object::Reference(id)) = s.dict.get(key) {
                    masks.insert(*id);
                }
            }
        }
    }
    let streams: Vec<ObjectId> = doc.objects.iter().filter(|(_, o)| matches!(o, Object::Stream(_))).map(|(id, _)| *id).collect();
    let new: Vec<(ObjectId, Stream)> = streams
        .par_iter()
        .filter_map(|id| {
            if stop() {
                return None;
            }
            let Some(Object::Stream(s)) = doc.objects.get(id) else { return None };
            lighter(&doc, s, pictures && !masks.contains(id), stop).filter(|n| n.content.len() < s.content.len()).map(|n| (*id, n))
        })
        .collect();
    for (id, s) in new {
        doc.objects.insert(id, Object::Stream(s));
    }
    pack(doc, stop)
}

/// Packs better a file this program has just made. The same file comes back if it cannot.
pub(crate) fn tidy(data: Vec<u8>, stop: Stop) -> Vec<u8> {
    let made = Document::load_mem(&data).map_err(invalid).and_then(|d| rebuild(d, false, stop));
    made.ok().filter(|m| m.len() < data.len()).unwrap_or(data)
}

/// Writes a document as small as it can be without looking at its pictures.
pub(crate) fn pack(mut doc: Document, stop: Stop) -> Result<Vec<u8>> {
    merge_twins(&mut doc);
    doc.prune_objects();
    if stop() {
        return Err(Error::Cancelled);
    }
    // Objects packed together came with PDF 1.5, and the first archive standard forbids them.
    let modern = !old_archive(&doc);
    let options = SaveOptions::builder().use_object_streams(modern).use_xref_streams(modern).compression_level(9).max_objects_per_stream(200).build();
    let mut out = Vec::new();
    doc.save_with_options(&mut out, options).map_err(invalid)?;
    Ok(out)
}

fn old_archive(doc: &Document) -> bool {
    let Some(meta) = doc.catalog().ok().and_then(|c| c.get_deref(b"Metadata", doc).ok()).and_then(|m| m.as_stream().ok()) else { return false };
    let text = meta.get_plain_content_with_limit(1 << 24).unwrap_or_else(|_| meta.content.clone());
    let text = String::from_utf8_lossy(&text);
    text.contains("<pdfaid:part>1<") || text.contains("pdfaid:part=\"1\"") || text.contains("pdfaid:part='1'")
}

fn number(d: &Dictionary, doc: &Document, key: &[u8]) -> Option<usize> {
    d.get_deref(key, doc).ok()?.as_i64().ok()?.try_into().ok()
}

fn lighter(doc: &Document, s: &Stream, lossy: bool, stop: Stop) -> Option<Stream> {
    let d = &s.dict;
    // Its data is elsewhere, or must stay readable by any program.
    if d.has(b"F") || d.has_type(b"Metadata") || d.has_type(b"XRef") || d.has_type(b"ObjStm") {
        return None;
    }
    let filters: Vec<&[u8]> = if d.has(b"Filter") { s.filters().ok()? } else { Vec::new() };
    let image = d.get(b"Subtype").and_then(Object::as_name).is_ok_and(|n| n == b"Image");
    let (last, others) = filters.split_last().map_or((&b""[..], &filters[..]), |(l, o)| (*l, o));
    match last {
        b"DCTDecode" | b"DCT" => {
            let data = if others.is_empty() {
                s.content.clone()
            } else {
                let mut first = Dictionary::new();
                first.set("Filter", others.iter().map(|f| Object::Name(f.to_vec())).collect::<Vec<_>>());
                Stream::new(first, s.content.clone()).decompressed_content_with_limit(LARGEST).ok()?
            };
            let colour_key = matches!(d.get_deref(b"Mask", doc), Ok(Object::Array(_)));
            let data = jpeg::bare(&data);
            let made = if lossy && image && !colour_key { images::photo(&data, stop).ok()?? } else { jpeg::repack(&data).ok()? };
            let mut dict = d.clone();
            dict.set("Filter", Object::Name(b"DCTDecode".to_vec()));
            // What the filters were told: only the one of the JPEG still means something.
            let told = match d.get_deref(b"DecodeParms", doc) {
                Ok(Object::Array(a)) => a.last().cloned(),
                Ok(Object::Dictionary(p)) if others.is_empty() => Some(Object::Dictionary(p.clone())),
                _ => None,
            };
            dict.remove(b"DecodeParms");
            if let Some(t) = told.filter(|t| !t.is_null()) {
                dict.set("DecodeParms", t);
            }
            Some(finish(dict, made))
        }
        b"" | b"FlateDecode" | b"Fl" | b"LZWDecode" | b"LZW" | b"ASCII85Decode" | b"A85" | b"ASCIIHexDecode" | b"AHx" | b"RunLengthDecode" | b"RL" => {
            if filters.iter().any(|f| matches!(*f, b"JPXDecode" | b"JBIG2Decode" | b"CCITTFaxDecode" | b"CCF" | b"Crypt")) {
                return None;
            }
            let plain = if filters.is_empty() { s.content.clone() } else { s.decompressed_content_with_limit(LARGEST).ok()? };
            let mut dict = d.clone();
            dict.remove(b"DecodeParms");
            dict.remove(b"DP");
            dict.set("Filter", Object::Name(b"FlateDecode".to_vec()));
            let mut best = (deflate(&plain), None);
            if image {
                let shape = (number(d, doc, b"Width")?, number(d, doc, b"Height")?, number(d, doc, b"BitsPerComponent").unwrap_or(1));
                let channels = channels(doc, d);
                if let (Some(n), 8) = (channels, shape.2)
                    && plain.len() >= shape.0 * shape.1 * n
                {
                    let rows = predicted(&plain[..shape.0 * shape.1 * n], shape.0 * n, n);
                    let packed = deflate(&rows);
                    if packed.len() < best.0.len() {
                        let mut p = Dictionary::new();
                        p.set("Predictor", 15);
                        p.set("Colors", n as i64);
                        p.set("BitsPerComponent", 8);
                        p.set("Columns", shape.0 as i64);
                        best = (packed, Some(p));
                    }
                    let plain_colours = matches!(n, 1 | 3) && !indexed(doc, d) && !d.has(b"Decode");
                    let colour_key = matches!(d.get_deref(b"Mask", doc), Ok(Object::Array(_)));
                    if lossy
                        && plain_colours
                        && !colour_key
                        && shape.0 * shape.1 >= 10_000
                        && let Ok(Some(photo)) = images::photo_from(&plain, shape.0, shape.1, n, stop)
                        && photo.len() * 100 < best.0.len() * 60
                    {
                        dict.set("Filter", Object::Name(b"DCTDecode".to_vec()));
                        return Some(finish(dict, photo));
                    }
                }
            }
            if let Some(p) = best.1 {
                dict.set("DecodeParms", p);
            }
            Some(finish(dict, best.0))
        }
        _ => None,
    }
}

fn finish(mut dict: Dictionary, content: Vec<u8>) -> Stream {
    dict.remove(b"DL");
    dict.set("Length", content.len() as i64);
    Stream { dict, content, allows_compression: false, start_position: None }
}

fn deflate(data: &[u8]) -> Vec<u8> {
    let level = if data.len() < 4 << 20 { 12 } else { 9 };
    let mut c = libdeflater::Compressor::new(libdeflater::CompressionLvl::new(level).unwrap_or_default());
    let mut out = vec![0; c.zlib_compress_bound(data.len())];
    let n = c.zlib_compress(data, &mut out).unwrap_or(0);
    out.truncate(n);
    if n == 0 { data.to_vec() } else { out }
}

/// Each row told from its neighbours, the way PNG does.
fn predicted(data: &[u8], width: usize, n: usize) -> Vec<u8> {
    let mut out = Vec::with_capacity(data.len() + data.len() / width.max(1) + 1);
    let zero = vec![0u8; width];
    let mut up = &zero[..];
    let mut tries = vec![vec![0u8; width]; 5];
    for row in data.chunks_exact(width) {
        for i in 0..width {
            let (a, b, c) = (if i >= n { row[i - n] } else { 0 }, up[i], if i >= n { up[i - n] } else { 0 });
            let p = a as i32 + b as i32 - c as i32;
            let (pa, pb, pc) = ((p - a as i32).abs(), (p - b as i32).abs(), (p - c as i32).abs());
            let paeth = if pa <= pb && pa <= pc { a } else if pb <= pc { b } else { c };
            tries[0][i] = row[i];
            tries[1][i] = row[i].wrapping_sub(a);
            tries[2][i] = row[i].wrapping_sub(b);
            tries[3][i] = row[i].wrapping_sub(((a as u16 + b as u16) / 2) as u8);
            tries[4][i] = row[i].wrapping_sub(paeth);
        }
        let cost = |t: &[u8]| t.iter().map(|v| (*v as i8).unsigned_abs() as u32).sum::<u32>();
        let best = (0..5).min_by_key(|k| cost(&tries[*k])).unwrap_or(0);
        out.push(best as u8);
        out.extend_from_slice(&tries[best]);
        up = row;
    }
    out
}

fn space<'a>(doc: &'a Document, d: &'a Dictionary) -> Option<&'a Object> {
    d.get_deref(b"ColorSpace", doc).ok()
}

fn indexed(doc: &Document, d: &Dictionary) -> bool {
    let Some(Object::Array(a)) = space(doc, d) else { return false };
    a.first().and_then(|n| n.as_name().ok()).is_some_and(|n| matches!(n, b"Indexed" | b"I" | b"Separation" | b"DeviceN" | b"Lab"))
}

/// Values for each point, where that is plain to see.
fn channels(doc: &Document, d: &Dictionary) -> Option<usize> {
    match space(doc, d)? {
        Object::Name(n) => match n.as_slice() {
            b"DeviceRGB" | b"RGB" => Some(3),
            b"DeviceGray" | b"G" => Some(1),
            b"DeviceCMYK" | b"CMYK" => Some(4),
            _ => None,
        },
        Object::Array(a) => match a.first()?.as_name().ok()? {
            b"CalRGB" | b"Lab" => Some(3),
            b"CalGray" | b"Indexed" | b"I" | b"Separation" => Some(1),
            b"ICCBased" => {
                let (_, o) = doc.dereference(a.get(1)?).ok()?;
                number(&o.as_stream().ok()?.dict, doc, b"N").filter(|n| matches!(n, 1 | 3 | 4))
            }
            _ => None,
        },
        _ => None,
    }
}

/// The same font or picture stored several times is kept once.
fn merge_twins(doc: &mut Document) {
    for _ in 0..3 {
        let mut seen: HashMap<Vec<u8>, ObjectId> = HashMap::new();
        let mut same: HashMap<ObjectId, ObjectId> = HashMap::new();
        for (id, o) in &doc.objects {
            let key = match o {
                Object::Stream(s) if !s.dict.has_type(b"Metadata") && !s.dict.has(b"StructParent") && !s.dict.has(b"StructParents") => {
                    let mut k = format!("{:?}", s.dict).into_bytes();
                    k.push(0);
                    k.extend_from_slice(&s.content);
                    k
                }
                Object::Dictionary(d) if d.has_type(b"Font") || d.has_type(b"FontDescriptor") || d.has_type(b"ExtGState") => {
                    format!("{d:?}").into_bytes()
                }
                _ => continue,
            };
            match seen.get(&key) {
                Some(first) => {
                    same.insert(*id, *first);
                }
                None => {
                    seen.insert(key, *id);
                }
            }
        }
        if same.is_empty() {
            return;
        }
        for o in doc.objects.values_mut() {
            point(o, &same);
        }
        for id in same.keys() {
            doc.objects.remove(id);
        }
    }
}

fn point(o: &mut Object, same: &HashMap<ObjectId, ObjectId>) {
    match o {
        Object::Reference(id) => {
            if let Some(n) = same.get(id) {
                *id = *n;
            }
        }
        Object::Array(a) => a.iter_mut().for_each(|v| point(v, same)),
        Object::Dictionary(d) => d.iter_mut().for_each(|(_, v)| point(v, same)),
        Object::Stream(s) => s.dict.iter_mut().for_each(|(_, v)| point(v, same)),
        _ => {}
    }
}

/// Draws the pages of both files and compares them.
fn same_pages(before: &hayro::hayro_syntax::Pdf, made: &[u8], stop: Stop) -> Result<bool> {
    const MOST: usize = 60;
    let Ok(after) = pdf::open(made.to_vec()) else { return Ok(false) };
    let count = before.pages().len();
    if after.pages().len() != count {
        return Ok(false);
    }
    let wanted: Vec<usize> = if count <= MOST { (0..count).collect() } else { (0..MOST).map(|i| i * (count - 1) / (MOST - 1)).collect() };
    for part in wanted.chunks(16) {
        let old = Mutex::new(HashMap::new());
        pdf::render_some(before, part, 60.0, stop, |i, p| {
            old.lock().unwrap_or_else(|e| e.into_inner()).insert(i, p);
            Ok(())
        })?;
        let good = Mutex::new(true);
        pdf::render_some(&after, part, 60.0, stop, |i, new| {
            let old = old.lock().unwrap_or_else(|e| e.into_inner()).remove(&i);
            let alike = old.is_some_and(|old| old.dimensions() == new.dimensions() && (old == new || images::close(&old, &new, new.width() as usize)));
            if !alike {
                *good.lock().unwrap_or_else(|e| e.into_inner()) = false;
            }
            Ok(())
        })?;
        if !good.into_inner().unwrap_or(false) {
            return Ok(false);
        }
    }
    Ok(true)
}
