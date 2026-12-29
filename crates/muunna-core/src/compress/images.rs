//! Pictures: the quality is found by measuring the difference, never guessed.

use super::jpeg;
use crate::{Error, Format, Result, image_conv, invalid};
use fast_ssim2::{PixelFormat, PixelView, Ssimulacra2Reference};
use image::ImageDecoder;
use std::path::Path;

/// SSIMULACRA2, made from what thousands of people could see: 100 is the same picture, and from
/// 85 on nobody tells the two apart, even by switching from one to the other.
pub const TARGET: f64 = 87.0;

/// Compares pictures with an original.
struct Meter {
    reference: Ssimulacra2Reference,
    size: (usize, usize),
}

impl Meter {
    fn new(rgb: &[u8], size: (usize, usize)) -> Option<Meter> {
        Some(Meter { reference: Ssimulacra2Reference::new(&view(rgb, size)?).ok()?, size })
    }

    fn score(&self, rgb: &[u8]) -> f64 {
        view(rgb, self.size).and_then(|v| self.reference.compare(&v).ok()).unwrap_or(0.0)
    }
}

fn view(rgb: &[u8], (w, h): (usize, usize)) -> Option<PixelView<'_>> {
    PixelView::new(rgb, w as u32, h as u32, w * 3, PixelFormat::RGB8_SRGB).ok()
}

/// How alike two pictures of the same size are.
pub fn likeness(a: &[u8], b: &[u8], size: (usize, usize)) -> Option<f64> {
    fast_ssim2::compute_ssimulacra2(&view(a, size)?, &view(b, size)?).ok()
}

/// Lowest quality that still looks the same, or nothing if none does.
pub fn search(low: u8, high: u8, target: f64, mut score: impl FnMut(u8) -> Result<f64>, stop: &(dyn Fn() -> bool + Sync)) -> Result<Option<u8>> {
    let (mut low, mut high, mut found) = (low, high, None);
    while low <= high {
        if stop() {
            return Err(Error::Cancelled);
        }
        let q = low + (high - low) / 2;
        if score(q)? >= target {
            found = Some(q);
            if q == 0 {
                break;
            }
            high = q - 1;
        } else {
            low = q + 1;
        }
    }
    Ok(found)
}

/// A lighter file, or nothing when this one cannot be made lighter without a visible loss.
pub fn compress(path: &Path, from: Format, stop: &(dyn Fn() -> bool + Sync)) -> Result<Option<Vec<u8>>> {
    match from {
        Format::Jpeg => photo(&std::fs::read(path)?, stop),
        Format::Png => png(&std::fs::read(path)?, stop).map(Some),
        Format::Webp => webp(&std::fs::read(path)?, stop),
        // These hold plain pixels: the same ones take far less room as PNG.
        Format::Bmp | Format::Tga | Format::Ppm => {
            let img = image_conv::load(path, from)?;
            if stop() {
                return Err(Error::Cancelled);
            }
            png(&image_conv::encode(&img, Format::Png, 100)?, stop).map(Some)
        }
        _ => Ok(None),
    }
}

/// JPEG. Tables, rotation, colour profile, place and date are kept as they are.
pub fn photo(data: &[u8], stop: &(dyn Fn() -> bool + Sync)) -> Result<Option<Vec<u8>>> {
    let lossy = match jpeg::planes(data)? {
        Some((full, head)) if full.width >= 16 && full.height >= 16 => lossy(&full, &head, data.len(), stop)?.map(|b| jpeg::complete(b, data, &head)),
        _ => None,
    };
    if stop() {
        return Err(Error::Cancelled);
    }
    // A small gain is not worth touching the pixels: they are then only packed better.
    if let Some(l) = lossy
        && l.len() * 100 < data.len() * 85
    {
        return Ok(Some(l));
    }
    Ok(Some(jpeg::repack(data)?))
}

/// Plain pixels as a photo, when nobody can tell.
pub fn photo_from(pixels: &[u8], width: usize, height: usize, channels: usize, stop: &(dyn Fn() -> bool + Sync)) -> Result<Option<Vec<u8>>> {
    match jpeg::Planes::from_pixels(pixels, width, height, channels) {
        Some(p) if width >= 16 && height >= 16 => lossy(&p, &jpeg::Head::plain(None), pixels.len(), stop),
        _ => Ok(None),
    }
}

fn lossy(full: &jpeg::Planes, head: &jpeg::Head, before: usize, stop: &(dyn Fn() -> bool + Sync)) -> Result<Option<Vec<u8>>> {
    let sample = full.sample(256, 4, 4);
    let piece = sample.as_ref().unwrap_or(full);
    let meter = Meter::new(&piece.rgb(), (piece.width, piece.height)).ok_or_else(|| invalid("JPEG"))?;
    let found = search(50, 95, TARGET, |q| Ok(meter.score(&jpeg::attempt(piece, q)?.rgb())), stop)?;
    let Some(mut quality) = found else { return Ok(None) };
    let whole = sample.is_some().then(|| full.rgb());
    // The pieces speak for the whole, save for pictures that are plain all over: these need more.
    while quality <= 97 {
        let made = jpeg::write(full, quality, head)?;
        if made.len() > before {
            break;
        }
        let Some(whole) = &whole else { return Ok(Some(made)) };
        let new = jpeg::planes(&made)?.ok_or_else(|| invalid("JPEG"))?.0;
        if likeness(whole, &new.rgb(), (full.width, full.height)).is_some_and(|s| s >= TARGET - 2.0) {
            return Ok(Some(made));
        }
        if stop() {
            return Err(Error::Cancelled);
        }
        quality += 3;
    }
    Ok(None)
}

/// PNG: the same pixels better packed, or 256 colours where that cannot be seen (screenshots, drawings).
pub fn png(data: &[u8], stop: &(dyn Fn() -> bool + Sync)) -> Result<Vec<u8>> {
    let same = pack(data)?;
    if stop() {
        return Err(Error::Cancelled);
    }
    if let Some(few) = few_colours(data) {
        let few = pack(&few)?;
        if few.len() * 100 < same.len() * 85 {
            return Ok(few);
        }
    }
    Ok(same)
}

/// A PNG without transparency as JPEG, for the files that hold their pictures inside.
pub fn png_as_photo(data: &[u8], stop: &(dyn Fn() -> bool + Sync)) -> Option<Vec<u8>> {
    let img = image::load_from_memory_with_format(data, image::ImageFormat::Png).ok()?;
    if img.color().bytes_per_pixel() / img.color().channel_count() > 1 {
        return None;
    }
    if png_parts(data)?.iter().any(|p| p.0 == b"acTL") {
        return None;
    }
    let profile = image::codecs::png::PngDecoder::new(std::io::Cursor::new(data)).ok()?.icc_profile().ok()?;
    if img.color().has_alpha() && img.to_rgba8().pixels().any(|p| p[3] != 255) {
        return None;
    }
    let (w, h) = (img.width() as usize, img.height() as usize);
    lossy(&jpeg::Planes::from_pixels(&img.into_rgb8(), w, h, 3).filter(|_| w >= 16 && h >= 16)?, &jpeg::Head::plain(profile.as_deref()), data.len() * 4, stop).ok()?
}

fn pack(data: &[u8]) -> Result<Vec<u8>> {
    let pixels = match data.get(16..24) {
        Some(b) => u32::from_be_bytes(b[..4].try_into().unwrap()) as u64 * u32::from_be_bytes(b[4..].try_into().unwrap()) as u64,
        None => return Err(invalid("PNG")),
    };
    // The deepest search takes minutes on a large photo, for hardly more.
    let mut o = oxipng::Options::from_preset(match pixels {
        0..=1_500_000 => 4,
        ..=6_000_000 => 3,
        _ => 2,
    });
    o.interlace = None;
    o.max_decompressed_size = Some(4 << 30);
    oxipng::optimize_from_memory(data, &o).map_err(invalid)
}

/// Score asked from a drawing reduced to 256 colours: higher than for a photo, flat areas hide nothing.
const EXACT: f64 = 90.0;

/// The same picture with a palette, or nothing if anyone could see it.
fn few_colours(data: &[u8]) -> Option<Vec<u8>> {
    let header = data.get(24..29)?;
    // Only plain pictures of 8 bits a colour, without animation nor interlacing.
    if header[0] != 8 || header[1] == 3 || header[4] != 0 {
        return None;
    }
    let parts = png_parts(data)?;
    if parts.iter().any(|p| p.0 == b"acTL") {
        return None;
    }
    let img = image::load_from_memory_with_format(data, image::ImageFormat::Png).ok()?.into_rgba8();
    let size = (img.width() as usize, img.height() as usize);
    if size.0 < 16 || size.1 < 16 {
        return None;
    }
    let source = quantizr::Image::new(&img, size.0, size.1).ok()?;
    let mut made = quantizr::QuantizeResult::quantize(&source, &quantizr::Options::default());
    made.set_dithering_level(0.0).ok()?;
    let mut indexes = vec![0u8; size.0 * size.1];
    made.remap_image(&source, &mut indexes).ok()?;
    let palette = made.get_palette();
    let palette: Vec<[u8; 4]> = palette.entries.iter().take(palette.count as usize).map(|c| [c.r, c.g, c.b, c.a]).collect();
    let new: Vec<u8> = indexes.iter().flat_map(|i| palette[*i as usize]).collect();
    if !close(&img, &new, size.0) || likeness(&opaque(&img, true), &opaque(&new, true), size)? < EXACT {
        return None;
    }
    let mut rows = Vec::with_capacity(indexes.len() + size.1);
    for r in indexes.chunks_exact(size.0) {
        rows.push(0);
        rows.extend_from_slice(r);
    }
    let mut packed = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::fast());
    std::io::Write::write_all(&mut packed, &rows).ok()?;
    let packed = packed.finish().ok()?;

    let mut out = data[..8].to_vec();
    let mut add = |name: &[u8], body: &[u8]| {
        out.extend_from_slice(&(body.len() as u32).to_be_bytes());
        let start = out.len();
        out.extend_from_slice(name);
        out.extend_from_slice(body);
        let mut crc = flate2::Crc::new();
        crc.update(&out[start..]);
        out.extend_from_slice(&crc.sum().to_be_bytes());
    };
    let mut done = false;
    for (name, body) in parts {
        match name {
            b"IHDR" => {
                let mut h = body.to_vec();
                h[9] = 3;
                add(name, &h);
            }
            b"IDAT" if !done => {
                done = true;
                add(b"PLTE", &palette.iter().flat_map(|c| [c[0], c[1], c[2]]).collect::<Vec<u8>>());
                if palette.iter().any(|c| c[3] < 255) {
                    add(b"tRNS", &palette.iter().map(|c| c[3]).collect::<Vec<u8>>());
                }
                add(b"IDAT", &packed);
            }
            // These speak of the former pixels.
            b"IDAT" | b"PLTE" | b"tRNS" | b"bKGD" | b"hIST" | b"sBIT" | b"sPLT" => {}
            _ => add(name, body),
        }
    }
    Some(out)
}

/// No small area may change colour: the overall score alone could miss a tiny icon on a large page.
pub fn close(old: &[u8], new: &[u8], width: usize) -> bool {
    const SIDE: usize = 8;
    old.chunks(width * 4 * SIDE).zip(new.chunks(width * 4 * SIDE)).all(|(a, b)| {
        (0..width).step_by(SIDE).all(|x| {
            let (from, to) = (x * 4, (x + SIDE).min(width) * 4);
            let (mut gap, mut n) = (0u32, 0u32);
            for (r, s) in a.chunks_exact(width * 4).zip(b.chunks_exact(width * 4)) {
                for (p, q) in r[from..to].chunks_exact(4).zip(s[from..to].chunks_exact(4)) {
                    let seen = p[3].max(q[3]) as u32;
                    let far = (0..3).map(|i| p[i].abs_diff(q[i]) as u32).max().unwrap_or(0) * seen / 255;
                    gap += far.max(p[3].abs_diff(q[3]) as u32);
                    n += 1;
                }
            }
            gap <= n * 5
        })
    })
}

fn png_parts(data: &[u8]) -> Option<Vec<(&[u8], &[u8])>> {
    let mut out = Vec::new();
    let mut p = 8;
    while p < data.len() {
        let n = u32::from_be_bytes(data.get(p..p + 4)?.try_into().ok()?) as usize;
        let name = data.get(p + 4..p + 8)?;
        out.push((name, data.get(p + 8..(p + 8).checked_add(n)?)?));
        p += 12 + n;
        if name == b"IEND" {
            break;
        }
    }
    Some(out)
}

/// WebP: the picture part is replaced, the rest of the file is kept.
fn webp(data: &[u8], stop: &(dyn Fn() -> bool + Sync)) -> Result<Option<Vec<u8>>> {
    let features = webp::BitstreamFeatures::new(data).ok_or_else(|| invalid("WebP"))?;
    if features.has_animation() {
        return Ok(None);
    }
    let old = webp::Decoder::new(data).decode().ok_or_else(|| invalid("WebP"))?;
    let (w, h) = (old.width(), old.height());
    let mut config = webp::WebPConfig::new().map_err(|_| invalid("WebP"))?;
    config.method = 6;
    let layout = if old.is_alpha() { webp::PixelLayout::Rgba } else { webp::PixelLayout::Rgb };
    let encoder = webp::Encoder::new(&old, layout, w, h);
    let write = |c: &webp::WebPConfig| encoder.encode_advanced(c).map(|m| m.to_vec()).map_err(|e| invalid(format!("{e:?}")));
    let made = if matches!(features.format(), Some(webp::BitstreamFormat::Lossless)) {
        config.lossless = 1;
        config.quality = 100.0;
        config.exact = 1;
        write(&config)?
    } else {
        config.use_sharp_yuv = 1;
        let size = (w as usize, h as usize);
        if size.0 < 16 || size.1 < 16 {
            return Ok(None);
        }
        let meter = Meter::new(&opaque(&old, old.is_alpha()), size).ok_or_else(|| invalid("WebP"))?;
        let mut best = None;
        let found = search(
            50,
            96,
            TARGET,
            |q| {
                config.quality = q as f32;
                let made = write(&config)?;
                let new = webp::Decoder::new(&made).decode().ok_or_else(|| invalid("WebP"))?;
                let s = meter.score(&opaque(&new, new.is_alpha()));
                if s >= TARGET {
                    best = Some(made);
                }
                Ok(s)
            },
            stop,
        )?;
        match (found, best) {
            // This format always loses a little more: only for a gain that counts.
            (Some(_), Some(b)) if b.len() * 100 < data.len() * 85 => b,
            _ => return Ok(None),
        }
    };
    Ok(transplant(data, &made, w, h, old.is_alpha()))
}

fn opaque(pixels: &[u8], alpha: bool) -> Vec<u8> {
    if !alpha {
        return pixels.to_vec();
    }
    // On grey, so that both light and dark edges show.
    pixels.chunks_exact(4).flat_map(|p| [0, 1, 2].map(|i| ((p[i] as u32 * p[3] as u32 + 128 * (255 - p[3] as u32) + 127) / 255) as u8)).collect()
}

fn chunks(data: &[u8]) -> Vec<(&[u8], &[u8])> {
    let mut out = Vec::new();
    let mut p = 12;
    while let Some(h) = data.get(p..p + 8) {
        let n = u32::from_le_bytes(h[4..].try_into().unwrap()) as usize;
        let Some(body) = data.get(p + 8..(p + 8).saturating_add(n)) else { break };
        out.push((&h[..4], body));
        p += 8 + n + n % 2;
    }
    out
}

/// The new picture in the old file, with its colour profile and its details.
fn transplant(old: &[u8], new: &[u8], w: u32, h: u32, alpha: bool) -> Option<Vec<u8>> {
    let rest: Vec<_> = chunks(old).into_iter().filter(|c| !matches!(c.0, b"VP8 " | b"VP8L" | b"VP8X" | b"ALPH")).collect();
    if rest.is_empty() {
        return Some(new.to_vec());
    }
    let has = |n: &[u8]| rest.iter().any(|c| c.0 == n);
    let mut x = vec![(has(b"ICCP") as u8) << 5 | (alpha as u8) << 4 | (has(b"EXIF") as u8) << 3 | (has(b"XMP ") as u8) << 2, 0, 0, 0];
    x.extend_from_slice(&(w - 1).to_le_bytes()[..3]);
    x.extend_from_slice(&(h - 1).to_le_bytes()[..3]);
    let mut out = b"RIFF\0\0\0\0WEBP".to_vec();
    let mut add = |name: &[u8], body: &[u8]| {
        out.extend_from_slice(name);
        out.extend_from_slice(&(body.len() as u32).to_le_bytes());
        out.extend_from_slice(body);
        if body.len() % 2 == 1 {
            out.push(0);
        }
    };
    add(b"VP8X", &x);
    rest.iter().filter(|c| c.0 == b"ICCP").for_each(|c| add(c.0, c.1));
    chunks(new).iter().filter(|c| matches!(c.0, b"ALPH" | b"VP8 " | b"VP8L")).for_each(|c| add(c.0, c.1));
    rest.iter().filter(|c| c.0 != b"ICCP").for_each(|c| add(c.0, c.1));
    let size = (out.len() - 8) as u32;
    out[4..8].copy_from_slice(&size.to_le_bytes());
    Some(out)
}
