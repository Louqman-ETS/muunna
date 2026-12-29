//! Sound. WAV and AIFF become FLAC: the very same sound, checked note for note.

use crate::{Error, Format, Result, invalid};
use flacenc::component::BitRepr;
use flacenc::error::Verify;

struct Pcm {
    channels: usize,
    bits: usize,
    rate: usize,
    samples: Vec<i32>,
    tags: Vec<(&'static str, String)>,
}

/// Nothing for the sounds FLAC cannot hold exactly (floating point, more than 24 bits).
pub fn lossless(data: &[u8], from: Format, stop: &(dyn Fn() -> bool + Sync)) -> Result<Option<Vec<u8>>> {
    let pcm = match from {
        Format::Wav => wav(data)?,
        _ => aiff(data)?,
    };
    let Some(pcm) = pcm.filter(|p| !p.samples.is_empty() && p.samples.len() % p.channels == 0) else { return Ok(None) };
    let mut config = flacenc::config::Encoder::default();
    config.multithread = true;
    let config = config.into_verified().map_err(|_| invalid("sound"))?;
    let source = flacenc::source::MemSource::from_samples(&pcm.samples, pcm.channels, pcm.bits, pcm.rate);
    let stream = flacenc::encode_with_fixed_block_size(&config, source, config.block_size).map_err(|_| invalid("sound"))?;
    if stop() {
        return Err(Error::Cancelled);
    }
    let mut sink = flacenc::bitsink::ByteSink::new();
    stream.write(&mut sink).map_err(|_| invalid("sound"))?;
    let flac = tagged(sink.as_slice(), &pcm.tags);
    // Read again and compared: a lossless file has to be one.
    let mut reader = claxon::FlacReader::new(&flac[..]).map_err(|_| invalid("sound"))?;
    let mut n = 0;
    for s in reader.samples() {
        if pcm.samples.get(n) != Some(&s.map_err(|_| invalid("sound"))?) {
            return Err(invalid("sound"));
        }
        n += 1;
    }
    if n != pcm.samples.len() { Err(invalid("sound")) } else { Ok(Some(flac)) }
}

/// Adds the title, the artist and so on after the first block, which describes the sound.
fn tagged(flac: &[u8], tags: &[(&str, String)]) -> Vec<u8> {
    const FIRST: usize = 4 + 4 + 34;
    if tags.is_empty() || flac.len() < FIRST {
        return flac.to_vec();
    }
    let mut block = Vec::new();
    let mut text = |s: &str| {
        block.extend_from_slice(&(s.len() as u32).to_le_bytes());
        block.extend_from_slice(s.as_bytes());
    };
    text("Muunna");
    let lines: Vec<String> = tags.iter().map(|(k, v)| format!("{k}={v}")).collect();
    block.extend_from_slice(&(lines.len() as u32).to_le_bytes());
    for l in &lines {
        block.extend_from_slice(&(l.len() as u32).to_le_bytes());
        block.extend_from_slice(l.as_bytes());
    }
    let mut out = flac[..FIRST].to_vec();
    let last = out[4] & 0x80;
    out[4] &= 0x7F;
    out.push(4 | last);
    out.extend_from_slice(&(block.len() as u32).to_be_bytes()[1..]);
    out.extend_from_slice(&block);
    out.extend_from_slice(&flac[FIRST..]);
    out
}

fn chunks(data: &[u8], little: bool) -> Vec<(&[u8], &[u8])> {
    let mut out = Vec::new();
    let mut p = 12;
    while let Some(h) = data.get(p..p + 8) {
        let b = h[4..].try_into().unwrap();
        let n = if little { u32::from_le_bytes(b) } else { u32::from_be_bytes(b) } as usize;
        // A recording stopped short announces more than it holds.
        let end = (p + 8).saturating_add(n).min(data.len());
        out.push((&h[..4], &data[p + 8..end]));
        p = (p + 8).saturating_add(n).saturating_add(n % 2);
    }
    out
}

fn wav(data: &[u8]) -> Result<Option<Pcm>> {
    if !data.starts_with(b"RIFF") {
        return Ok(None);
    }
    let parts = chunks(data, true);
    let find = |n: &[u8]| parts.iter().find(|c| c.0 == n).map(|c| c.1);
    let f = find(b"fmt ").filter(|f| f.len() >= 16).ok_or_else(|| invalid("WAV"))?;
    let u16_at = |p: usize| u16::from_le_bytes([f[p], f[p + 1]]) as usize;
    let kind = if u16_at(0) == 0xFFFE && f.len() >= 26 { u16_at(24) } else { u16_at(0) };
    let (channels, bits) = (u16_at(2), u16_at(14));
    let rate = u32::from_le_bytes(f[4..8].try_into().unwrap()) as usize;
    let sound = find(b"data").ok_or_else(|| invalid("WAV"))?;
    if kind != 1 || !fits(channels, bits, rate) || u16_at(12) != channels * bits / 8 {
        return Ok(None);
    }
    let samples = match bits {
        16 => sound.chunks_exact(2).map(|b| i16::from_le_bytes([b[0], b[1]]) as i32).collect(),
        _ => sound.chunks_exact(3).map(|b| i32::from_le_bytes([0, b[0], b[1], b[2]]) >> 8).collect(),
    };
    let mut tags = Vec::new();
    for (_, list) in parts.iter().filter(|c| c.0 == b"LIST" && c.1.starts_with(b"INFO")) {
        // The same layout, eight bytes later than in a whole file.
        let shifted = [&[0; 8], *list].concat();
        for (name, text) in chunks(&shifted, true) {
            let key = match name {
                b"INAM" => "TITLE",
                b"IART" => "ARTIST",
                b"IPRD" => "ALBUM",
                b"ICRD" => "DATE",
                b"IGNR" => "GENRE",
                b"ICMT" => "COMMENT",
                b"ITRK" | b"IPRT" => "TRACKNUMBER",
                _ => continue,
            };
            let text = crate::doc::text::decode(text).trim_end_matches('\0').trim().to_string();
            if !text.is_empty() {
                tags.push((key, text));
            }
        }
    }
    Ok(Some(Pcm { channels, bits, rate, samples: whole(samples, channels), tags }))
}

fn fits(channels: usize, bits: usize, rate: usize) -> bool {
    (1..=8).contains(&channels) && matches!(bits, 16 | 24) && (1..=96_000).contains(&rate)
}

fn whole(mut samples: Vec<i32>, channels: usize) -> Vec<i32> {
    samples.truncate(samples.len() / channels * channels);
    samples
}

fn aiff(data: &[u8]) -> Result<Option<Pcm>> {
    let little = match data.get(8..12) {
        Some(b"AIFF" | b"AIFC") if data.starts_with(b"FORM") => &data[8..12] == b"AIFC",
        _ => return Ok(None),
    };
    let parts = chunks(data, false);
    let find = |n: &[u8]| parts.iter().find(|c| c.0 == n).map(|c| c.1);
    let c = find(b"COMM").filter(|c| c.len() >= 18).ok_or_else(|| invalid("AIFF"))?;
    // Compressed kinds are left alone; "sowt" is only the other byte order.
    let swapped = match (little, c.get(18..22)) {
        (false, _) | (true, Some(b"NONE")) => false,
        (true, Some(b"sowt")) => true,
        _ => return Ok(None),
    };
    let channels = u16::from_be_bytes([c[0], c[1]]) as usize;
    let bits = u16::from_be_bytes([c[6], c[7]]) as usize;
    let power = (u16::from_be_bytes([c[8], c[9]]) & 0x7FFF) as i32 - 16383 - 63;
    let rate = (u64::from_be_bytes(c[10..18].try_into().unwrap()) as f64 * 2f64.powi(power)).round() as usize;
    if !fits(channels, bits, rate) {
        return Ok(None);
    }
    let sound = find(b"SSND").and_then(|s| s.get(8..)).ok_or_else(|| invalid("AIFF"))?;
    let samples = match (bits, swapped) {
        (16, false) => sound.chunks_exact(2).map(|b| i16::from_be_bytes([b[0], b[1]]) as i32).collect(),
        (16, true) => sound.chunks_exact(2).map(|b| i16::from_le_bytes([b[0], b[1]]) as i32).collect(),
        (_, false) => sound.chunks_exact(3).map(|b| i32::from_be_bytes([b[0], b[1], b[2], 0]) >> 8).collect(),
        (_, true) => sound.chunks_exact(3).map(|b| i32::from_le_bytes([0, b[0], b[1], b[2]]) >> 8).collect(),
    };
    let mut tags = Vec::new();
    for (name, key) in [(b"NAME", "TITLE"), (b"AUTH", "ARTIST"), (b"ANNO", "COMMENT")] {
        if let Some(t) = find(name).map(|t| crate::doc::text::decode(t).trim_end_matches('\0').trim().to_string()).filter(|t| !t.is_empty()) {
            tags.push((key, t));
        }
    }
    Ok(Some(Pcm { channels, bits, rate, samples: whole(samples, channels), tags }))
}
