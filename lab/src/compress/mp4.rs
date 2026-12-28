//! What a phone writes in a video beside its pictures: when, where, and with which device.

use std::fs::File;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::Path;

/// More than any description needs, without filling the memory for a damaged file.
const MOST: u64 = 64 << 20;

/// Kind, start and length of each box between two places.
fn boxes(f: &mut File, mut at: u64, end: u64) -> std::io::Result<Vec<([u8; 4], u64, u64)>> {
    let mut out = Vec::new();
    while at + 8 <= end && out.len() < 10_000 {
        f.seek(SeekFrom::Start(at))?;
        let mut head = [0; 16];
        f.read_exact(&mut head[..8])?;
        let mut size = u32::from_be_bytes(head[..4].try_into().unwrap()) as u64;
        let kind = head[4..8].try_into().unwrap();
        if size == 1 {
            f.read_exact(&mut head[8..])?;
            size = u64::from_be_bytes(head[8..].try_into().unwrap());
        } else if size == 0 {
            size = end - at;
        }
        if size < 8 || size > end - at {
            return Err(std::io::ErrorKind::InvalidData.into());
        }
        out.push((kind, at, size));
        at += size;
    }
    Ok(out)
}

fn read(f: &mut File, at: u64, size: u64) -> std::io::Result<Vec<u8>> {
    if size > MOST {
        return Err(std::io::ErrorKind::InvalidData.into());
    }
    let mut b = vec![0; size as usize];
    f.seek(SeekFrom::Start(at))?;
    f.read_exact(&mut b)?;
    Ok(b)
}

/// Copies the descriptions of a video into another one. A file laid out in another way is left as it is.
#[cfg(any(windows, test))]
pub fn carry(from: &Path, to: &Path) {
    let _ = carry_day(from, to);
    let _ = carry_all(from, to);
}

/// The day alone, whatever the place of the description in the file: its size does not change.
pub fn carry_day(from: &Path, to: &Path) -> std::io::Result<()> {
    let of = |f: &mut File| -> std::io::Result<_> {
        let end = f.metadata()?.len();
        let moov = boxes(f, 0, end)?.into_iter().find(|b| &b.0 == b"moov").ok_or(std::io::ErrorKind::NotFound)?;
        let general = boxes(f, moov.1 + 8, moov.1 + moov.2)?.into_iter().find(|b| &b.0 == b"mvhd").ok_or(std::io::ErrorKind::NotFound)?;
        Ok((general.1, read(f, general.1, general.2)?))
    };
    let old = of(&mut File::open(from)?)?.1;
    let mut f = File::options().read(true).write(true).open(to)?;
    let (at, mut general) = of(&mut f)?;
    date(&old, &mut general);
    f.seek(SeekFrom::Start(at))?;
    f.write_all(&general)
}

#[cfg(any(windows, test))]
fn carry_all(from: &Path, to: &Path) -> std::io::Result<bool> {
    let mut old = File::open(from)?;
    let end = old.metadata()?.len();
    let Some(&(_, at, size)) = boxes(&mut old, 0, end)?.iter().find(|b| &b.0 == b"moov") else { return Ok(false) };
    let mut more = Vec::new();
    for (kind, at, size) in boxes(&mut old, at + 8, at + size)? {
        match &kind {
            b"udta" | b"meta" => more.push((kind, read(&mut old, at, size)?)),
            _ => {}
        }
    }
    let mut new = File::options().read(true).write(true).open(to)?;
    let end = new.metadata()?.len();
    let all = boxes(&mut new, 0, end)?;
    // Only at the end of the file can this part grow without moving the pictures.
    let Some(&(_, at, size)) = all.last().filter(|b| &b.0 == b"moov") else { return Ok(false) };
    let whole = read(&mut new, at, size)?;
    let mut made = whole[..8].to_vec();
    for (kind, start, size) in boxes(&mut new, at + 8, at + size)? {
        if more.iter().any(|m| m.0 == kind) {
            continue;
        }
        made.extend(&whole[(start - at) as usize..][..size as usize]);
    }
    more.iter().for_each(|m| made.extend(&m.1));
    let size = u32::try_from(made.len()).map_err(|_| std::io::ErrorKind::InvalidData)?;
    made[..4].copy_from_slice(&size.to_be_bytes());
    new.seek(SeekFrom::Start(at))?;
    new.write_all(&made)?;
    new.set_len(at + made.len() as u64)?;
    Ok(true)
}

/// The day it was taken, in the general description.
fn date(from: &[u8], to: &mut [u8]) {
    let when = match from.get(8) {
        Some(0) => from.get(12..16).map(|b| u32::from_be_bytes(b.try_into().unwrap()) as u64),
        Some(1) => from.get(12..20).map(|b| u64::from_be_bytes(b.try_into().unwrap())),
        _ => None,
    };
    let Some(when) = when.filter(|w| *w > 0) else { return };
    match (to.get(8), u32::try_from(when)) {
        (Some(0), Ok(w)) if to.len() >= 16 => to[12..16].copy_from_slice(&w.to_be_bytes()),
        (Some(1), _) if to.len() >= 20 => to[12..20].copy_from_slice(&when.to_be_bytes()),
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn part(kind: &[u8; 4], data: &[u8]) -> Vec<u8> {
        [&(data.len() as u32 + 8).to_be_bytes()[..], kind, data].concat()
    }

    fn general(day: u32) -> Vec<u8> {
        part(b"mvhd", &[&[0; 4][..], &day.to_be_bytes(), &[9; 12]].concat())
    }

    #[test]
    fn the_day_and_the_place_are_carried() {
        let d = std::env::temp_dir().join(format!("muunna-mp4-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let (a, b) = (d.join("a"), d.join("b"));
        let place = part(b"udta", b"+45.50-073.57/");
        std::fs::write(&a, [part(b"moov", &[general(77), place.clone()].concat()), part(b"mdat", b"old")].concat()).unwrap();
        let start = [part(b"ftyp", b"isom"), part(b"mdat", b"new pictures")].concat();
        std::fs::write(&b, [start.clone(), part(b"moov", &[general(99), part(b"udta", b"nothing"), part(b"trak", b"1")].concat())].concat()).unwrap();
        carry(&a, &b);
        let want = [start, part(b"moov", &[general(77), part(b"trak", b"1"), place].concat())].concat();
        assert_eq!(std::fs::read(&b).unwrap(), want);
        // Pictures after the description: nothing is touched.
        let other = std::fs::read(&a).unwrap();
        assert!(!carry_all(&b, &a).unwrap());
        assert_eq!(std::fs::read(&a).unwrap(), other);
        std::fs::remove_dir_all(d).unwrap();
    }
}
