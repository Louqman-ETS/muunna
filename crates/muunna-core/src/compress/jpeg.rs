//! JPEG, through the colour planes themselves: no detour by RGB, no change of size.

use crate::{Error, Result, invalid};
use mozjpeg_sys::*;
use std::ffi::{c_int, c_uint, c_ulong};

/// One colour plane, padded to whole blocks.
#[derive(Clone)]
pub struct Plane {
    pub h: usize,
    pub v: usize,
    pub stride: usize,
    pub rows: usize,
    pub data: Vec<u8>,
}

/// A picture as JPEG holds it: brightness, then two colours at their own resolution.
#[derive(Clone)]
pub struct Planes {
    pub width: usize,
    pub height: usize,
    pub planes: Vec<Plane>,
}

type Marker = (u8, Vec<u8>);

struct Reader {
    c: Box<jpeg_decompress_struct>,
    _err: Box<jpeg_error_mgr>,
}

impl Drop for Reader {
    fn drop(&mut self) {
        unsafe { jpeg_destroy_decompress(&mut self.c) }
    }
}

struct Writer {
    c: Box<jpeg_compress_struct>,
    _err: Box<jpeg_error_mgr>,
    out: Box<(*mut u8, c_ulong)>,
}

impl Drop for Writer {
    fn drop(&mut self) {
        unsafe {
            jpeg_destroy_compress(&mut self.c);
            free(self.out.0.cast());
        }
    }
}

unsafe extern "C" {
    fn free(p: *mut std::ffi::c_void);
}

/// The library must never end the program: a damaged file unwinds up to `guard`.
extern "C-unwind" fn fail(_: &mut jpeg_common_struct) {
    std::panic::resume_unwind(Box::new(()));
}

/// Counts the oddities met on the way without printing them.
extern "C-unwind" fn silent(c: &mut jpeg_common_struct, level: c_int) {
    if level < 0 {
        unsafe { (*c.err).num_warnings += 1 };
    }
}

fn errors() -> Box<jpeg_error_mgr> {
    unsafe {
        let mut e: Box<jpeg_error_mgr> = Box::new(std::mem::zeroed());
        jpeg_std_error(&mut e);
        e.error_exit = Some(fail);
        e.emit_message = Some(silent);
        e
    }
}

fn guard<T>(f: impl FnOnce() -> Result<T>) -> Result<T> {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(f)).unwrap_or_else(|_| Err(invalid("JPEG")))
}

impl Reader {
    /// `data` has to outlive the reader.
    unsafe fn open(data: &[u8], markers: bool) -> Result<Reader> {
        unsafe {
            let mut err = errors();
            let mut c: Box<jpeg_decompress_struct> = Box::new(std::mem::zeroed());
            c.common.err = &mut *err;
            jpeg_create_decompress(&mut *c);
            let mut r = Reader { c, _err: err };
            jpeg_mem_src(&mut r.c, data.as_ptr(), c_ulong::try_from(data.len()).map_err(invalid)?);
            if markers {
                jpeg_save_markers(&mut r.c, 0xFE, 0xFFFF);
                for m in 0..16 {
                    jpeg_save_markers(&mut r.c, 0xE0 + m, 0xFFFF);
                }
            }
            jpeg_read_header(&mut r.c, 1);
            Ok(r)
        }
    }

    fn markers(&self) -> Vec<Marker> {
        let mut out = Vec::new();
        let mut m = self.c.marker_list;
        while let Some(k) = unsafe { m.as_ref() } {
            let data = unsafe { std::slice::from_raw_parts(k.data, k.data_length as usize) };
            // The library writes these two by itself.
            let own = (k.marker == 0xE0 && data.starts_with(b"JFIF\0")) || (k.marker == 0xEE && data.starts_with(b"Adobe"));
            if !own {
                out.push((k.marker, data.to_vec()));
            }
            m = k.next;
        }
        out
    }
}

impl Writer {
    unsafe fn new() -> Writer {
        unsafe {
            let mut err = errors();
            let mut c: Box<jpeg_compress_struct> = Box::new(std::mem::zeroed());
            c.common.err = &mut *err;
            jpeg_create_compress(&mut *c);
            let mut w = Writer { c, _err: err, out: Box::new((std::ptr::null_mut(), 0)) };
            let out: *mut (*mut u8, c_ulong) = &mut *w.out;
            jpeg_mem_dest(&mut w.c, &raw mut (*out).0, &raw mut (*out).1);
            w
        }
    }

    unsafe fn mark(&mut self, markers: &[Marker]) {
        for (m, d) in markers {
            unsafe { jpeg_write_marker(&mut self.c, *m as c_int, d.as_ptr(), d.len() as c_uint) };
        }
    }

    unsafe fn finish(mut self) -> Vec<u8> {
        unsafe {
            jpeg_finish_compress(&mut self.c);
            if self.out.0.is_null() { Vec::new() } else { std::slice::from_raw_parts(self.out.0, self.out.1 as usize).to_vec() }
        }
    }
}

/// What has to be carried from the original to the new file.
pub struct Head {
    markers: Vec<Marker>,
    jfif: bool,
    adobe: bool,
    density: (u8, u16, u16),
    end: usize,
}

impl Head {
    /// For a new file, with the colour profile of the original.
    pub fn plain(profile: Option<&[u8]>) -> Head {
        let parts: Vec<&[u8]> = profile.map(|p| p.chunks(65_000).collect()).unwrap_or_default();
        let markers = parts
            .iter()
            .enumerate()
            .map(|(i, p)| (0xE2, [b"ICC_PROFILE\0", &[i as u8 + 1, parts.len() as u8][..], p].concat()))
            .collect();
        Head { markers, jfif: true, adobe: false, density: (0, 1, 1), end: 0 }
    }
}

/// Where the picture ends: phones and cameras put more behind it (light map, second picture, clip).
unsafe fn end(r: &Reader, data: &[u8]) -> usize {
    data.len() - unsafe { (*r.c.src).bytes_in_buffer }.min(data.len())
}

/// Puts what followed the original picture behind the new one, and says where it went.
fn with_rest(mut new: Vec<u8>, old: &[u8], end: usize) -> Vec<u8> {
    let rest = &old[end..];
    if rest.iter().all(|b| *b == 0) {
        return new;
    }
    let moved = new.len();
    move_index(&mut new, old, end, moved);
    new.extend_from_slice(rest);
    new
}

/// The index of the pictures of one file ("MPF") counts bytes from its own place.
fn move_index(new: &mut [u8], old: &[u8], old_end: usize, new_end: usize) -> Option<()> {
    let (was, now) = (segment(old, 0xE2, b"MPF\0")?.0 + 4, segment(new, 0xE2, b"MPF\0")?);
    let base = now.0 + 4;
    let index = new.get_mut(base..now.1)?;
    let little = index.starts_with(b"II");
    let u16_at = |d: &[u8], p: usize| {
        let b = d.get(p..p + 2)?.try_into().ok()?;
        Some(if little { u16::from_le_bytes(b) } else { u16::from_be_bytes(b) } as usize)
    };
    let u32_at = |d: &[u8], p: usize| {
        let b = d.get(p..p + 4)?.try_into().ok()?;
        Some(if little { u32::from_le_bytes(b) } else { u32::from_be_bytes(b) } as usize)
    };
    let bytes = |v: usize| if little { (v as u32).to_le_bytes() } else { (v as u32).to_be_bytes() };
    let directory = u32_at(index, 4)?;
    for i in 0..u16_at(index, directory)? {
        let entry = directory + 2 + i * 12;
        if u16_at(index, entry)? != 0xB002 {
            continue;
        }
        let list = u32_at(index, entry + 8)?;
        for k in 0..u32_at(index, entry + 4)? / 16 {
            let p = list + k * 16;
            let offset = u32_at(index, p + 8)?;
            if offset == 0 {
                index.get_mut(p + 4..p + 8)?.copy_from_slice(&bytes(new_end));
            } else {
                let moved = (offset + was + new_end).checked_sub(old_end + base)?;
                index.get_mut(p + 8..p + 12)?.copy_from_slice(&bytes(moved));
            }
        }
    }
    Some(())
}

fn head(r: &Reader, data: &[u8]) -> Head {
    Head {
        markers: r.markers(),
        jfif: segment(data, 0xE0, b"JFIF\0").is_some(),
        adobe: segment(data, 0xEE, b"Adobe").is_some(),
        density: (r.c.density_unit, r.c.X_density, r.c.Y_density),
        end: data.len(),
    }
}

/// Content of the first segment of that kind that starts so, ahead of the picture itself.
fn segment(data: &[u8], marker: u8, start: &[u8]) -> Option<(usize, usize)> {
    let mut p = 2;
    while let Some(&[0xFF, m, a, b]) = data.get(p..p + 4) {
        if m == 0xFF {
            p += 1;
            continue;
        }
        if m == 0xDA {
            return None;
        }
        let next = p + 2 + u16::from_be_bytes([a, b]) as usize;
        if m == marker && data.get(p + 4..next)?.starts_with(start) {
            return Some((p + 4, next));
        }
        p = next;
    }
    None
}

/// Without what only a file of its own needs: date, place, preview.
pub fn bare(data: &[u8]) -> Vec<u8> {
    let mut out = data[..data.len().min(2)].to_vec();
    let mut p = 2;
    while let Some(&[0xFF, m, a, b]) = data.get(p..p + 4) {
        let next = p + 2 + u16::from_be_bytes([a, b]) as usize;
        if m == 0xDA || m == 0xFF || next > data.len() {
            break;
        }
        // The first and the "Adobe" one say how to read the colours.
        if !matches!(m, 0xE1..=0xED | 0xEF | 0xFE) {
            out.extend_from_slice(&data[p..next]);
        }
        p = next;
    }
    out.extend_from_slice(&data[p.min(data.len())..]);
    out
}

/// Same picture to the last bit, better packed.
pub fn repack(data: &[u8]) -> Result<Vec<u8>> {
    guard(|| unsafe {
        let mut r = Reader::open(data, true)?;
        let head = head(&r, data);
        let coefficients = jpeg_read_coefficients(&mut r.c);
        damaged(&r)?;
        let mut w = Writer::new();
        jpeg_copy_critical_parameters(&r.c, &mut w.c);
        w.c.optimize_coding = 1;
        jpeg_c_set_bool_param(&mut w.c, J_BOOLEAN_PARAM::JBOOLEAN_OPTIMIZE_SCANS, 0);
        jpeg_simple_progression(&mut w.c);
        w.c.write_JFIF_header = head.jfif as _;
        w.c.write_Adobe_marker = head.adobe as _;
        jpeg_write_coefficients(&mut w.c, coefficients);
        w.mark(&head.markers);
        let out = w.finish();
        jpeg_finish_decompress(&mut r.c);
        Ok(with_rest(out, data, end(&r, data)))
    })
}

/// A file cut short or with bad data is better left alone.
fn damaged(r: &Reader) -> Result<()> {
    let warnings = unsafe { (*r.c.common.err).num_warnings };
    if warnings > 0 { Err(invalid("JPEG")) } else { Ok(()) }
}

/// The colour planes, or nothing for the kinds better left as they are (CMYK, RGB inside).
pub fn planes(data: &[u8]) -> Result<Option<(Planes, Head)>> {
    guard(|| unsafe {
        let mut r = Reader::open(data, true)?;
        let mut head = head(&r, data);
        let count = r.c.num_components as usize;
        if !matches!((r.c.jpeg_color_space, count), (J_COLOR_SPACE::JCS_YCbCr, 3) | (J_COLOR_SPACE::JCS_GRAYSCALE, 1)) {
            return Ok(None);
        }
        r.c.raw_data_out = 1;
        r.c.do_fancy_upsampling = 0;
        r.c.out_color_space = r.c.jpeg_color_space;
        jpeg_start_decompress(&mut r.c);
        let (width, height) = (r.c.image_width as usize, r.c.image_height as usize);
        let (mh, mv) = (r.c.max_h_samp_factor as usize, r.c.max_v_samp_factor as usize);
        let units = (width.div_ceil(mh * 8), height.div_ceil(mv * 8));
        let info = std::slice::from_raw_parts(r.c.comp_info, count);
        if info.iter().any(|c| mh % c.h_samp_factor as usize != 0 || mv % c.v_samp_factor as usize != 0) {
            return Ok(None);
        }
        // Asked now: the library forgets all this once the picture is read.
        let known: Vec<(usize, usize)> = info.iter().map(|c| (c.width_in_blocks as usize * 8, c.height_in_blocks as usize * 8)).collect();
        let mut planes: Vec<Plane> = info
            .iter()
            .map(|c| {
                let (h, v) = (c.h_samp_factor as usize, c.v_samp_factor as usize);
                let (stride, rows) = (units.0 * h * 8, units.1 * v * 8);
                Plane { h, v, stride, rows, data: vec![0; stride * rows] }
            })
            .collect();
        for unit in 0..units.1 {
            let mut lines: Vec<Vec<*mut u8>> = planes
                .iter_mut()
                .map(|p| {
                    let n = p.v * 8;
                    let part = &mut p.data[unit * n * p.stride..(unit + 1) * n * p.stride];
                    part.chunks_exact_mut(p.stride).map(|r| r.as_mut_ptr()).collect()
                })
                .collect();
            let mut tops: Vec<*mut *mut u8> = lines.iter_mut().map(|l| l.as_mut_ptr()).collect();
            if jpeg_read_raw_data(&mut r.c, tops.as_mut_ptr().cast(), (mv * 8) as _) == 0 {
                return Err(invalid("JPEG"));
            }
        }
        damaged(&r)?;
        jpeg_finish_decompress(&mut r.c);
        head.end = end(&r, data);
        // Blocks past the edge are not always decoded: repeat the last column that is.
        for (p, known) in planes.iter_mut().zip(known) {
            let (across, down) = (known.0.min(p.stride), known.1.min(p.rows));
            for row in p.data.chunks_exact_mut(p.stride) {
                let last = row[across - 1];
                row[across..].fill(last);
            }
            let last = p.data[(down - 1) * p.stride..down * p.stride].to_vec();
            for row in p.data[down * p.stride..].chunks_exact_mut(p.stride) {
                row.copy_from_slice(&last);
            }
        }
        Ok(Some((Planes { width, height, planes }, head)))
    })
}

/// The new file, with everything the original held beside its pixels.
pub fn write(p: &Planes, quality: u8, head: &Head) -> Result<Vec<u8>> {
    encode(p, quality, Some(head))
}

/// Adds what followed the picture in the original.
pub fn complete(new: Vec<u8>, original: &[u8], head: &Head) -> Vec<u8> {
    with_rest(new, original, head.end)
}

/// Without a head it is only a trial: same pixels, packed in a hurry.
fn encode(p: &Planes, quality: u8, head: Option<&Head>) -> Result<Vec<u8>> {
    guard(|| unsafe {
        let mut w = Writer::new();
        let count = p.planes.len();
        let space = if count == 1 { J_COLOR_SPACE::JCS_GRAYSCALE } else { J_COLOR_SPACE::JCS_YCbCr };
        w.c.image_width = p.width as _;
        w.c.image_height = p.height as _;
        w.c.input_components = count as _;
        w.c.in_color_space = space;
        jpeg_set_defaults(&mut w.c);
        jpeg_set_colorspace(&mut w.c, space);
        jpeg_set_quality(&mut w.c, quality as _, 1);
        w.c.raw_data_in = 1;
        for (i, plane) in p.planes.iter().enumerate() {
            let c = &mut *w.c.comp_info.add(i);
            c.h_samp_factor = plane.h as _;
            c.v_samp_factor = plane.v as _;
        }
        // Trying 64 ways of ordering the data takes as long as all the rest, for 1 %.
        jpeg_c_set_bool_param(&mut w.c, J_BOOLEAN_PARAM::JBOOLEAN_OPTIMIZE_SCANS, 0);
        if head.is_some() {
            jpeg_simple_progression(&mut w.c);
        } else {
            w.c.scan_info = std::ptr::null();
            w.c.num_scans = 0;
        }
        if let Some(h) = head {
            w.c.write_JFIF_header = h.jfif as _;
            w.c.write_Adobe_marker = h.adobe as _;
            (w.c.density_unit, w.c.X_density, w.c.Y_density) = h.density;
        }
        jpeg_start_compress(&mut w.c, 1);
        if let Some(h) = head {
            w.mark(&h.markers);
        }
        let mv = p.planes.iter().map(|c| c.v).max().unwrap_or(1);
        for unit in 0..p.height.div_ceil(mv * 8) {
            let lines: Vec<Vec<*const u8>> = p
                .planes
                .iter()
                .map(|p| {
                    let n = p.v * 8;
                    p.data[unit * n * p.stride..(unit + 1) * n * p.stride].chunks_exact(p.stride).map(|r| r.as_ptr()).collect()
                })
                .collect();
            let tops: Vec<*const *const u8> = lines.iter().map(|l| l.as_ptr()).collect();
            if jpeg_write_raw_data(&mut w.c, tops.as_ptr().cast(), (mv * 8) as _) == 0 {
                return Err(Error::Other("JPEG".into()));
            }
        }
        Ok(w.finish())
    })
}

/// What the picture becomes at that quality.
pub fn attempt(p: &Planes, quality: u8) -> Result<Planes> {
    planes(&encode(p, quality, None)?)?.map(|p| p.0).ok_or_else(|| invalid("JPEG"))
}

impl Planes {
    /// From grey or RGB pixels, colours at full size: sharp edges stay sharp.
    pub fn from_pixels(data: &[u8], width: usize, height: usize, channels: usize) -> Option<Planes> {
        if width == 0 || height == 0 || data.len() < width * height * channels || width > 65500 || height > 65500 {
            return None;
        }
        let (stride, rows) = (width.next_multiple_of(8), height.next_multiple_of(8));
        let mut planes: Vec<Plane> = (0..channels).map(|_| Plane { h: 1, v: 1, stride, rows, data: vec![0; stride * rows] }).collect();
        for j in 0..rows {
            let row = &data[j.min(height - 1) * width * channels..][..width * channels];
            for i in 0..stride {
                let p = &row[i.min(width - 1) * channels..][..channels];
                let at = j * stride + i;
                if channels == 1 {
                    planes[0].data[at] = p[0];
                    continue;
                }
                let (r, g, b) = (p[0] as i32, p[1] as i32, p[2] as i32);
                planes[0].data[at] = ((19595 * r + 38470 * g + 7471 * b + 32768) >> 16) as u8;
                planes[1].data[at] = (((-11059 * r - 21709 * g + 32768 * b + 32767) >> 16) + 128).clamp(0, 255) as u8;
                planes[2].data[at] = (((32768 * r - 27439 * g - 5329 * b + 32767) >> 16) + 128).clamp(0, 255) as u8;
            }
        }
        Some(Planes { width, height, planes })
    }

    /// RGB for the measure of what the eye sees.
    pub fn rgb(&self) -> Vec<u8> {
        let mut out = vec![0u8; self.width * self.height * 3];
        let y = &self.planes[0];
        for (j, row) in out.chunks_exact_mut(self.width * 3).enumerate() {
            let luma = &y.data[j * y.stride..];
            if self.planes.len() == 1 {
                for (o, l) in row.chunks_exact_mut(3).zip(luma) {
                    o.fill(*l);
                }
                continue;
            }
            let (b, r) = (&self.planes[1], &self.planes[2]);
            let (bh, rh) = (y.h / b.h, y.h / r.h);
            let blue = &b.data[j * b.v / y.v * b.stride..];
            let red = &r.data[j * r.v / y.v * r.stride..];
            for (i, o) in row.chunks_exact_mut(3).enumerate() {
                let (l, cb, cr) = (luma[i] as i32, blue[i / bh] as i32 - 128, red[i / rh] as i32 - 128);
                o[0] = (l + ((91881 * cr + 32768) >> 16)).clamp(0, 255) as u8;
                o[1] = (l - ((22554 * cb + 46802 * cr + 32768) >> 16)).clamp(0, 255) as u8;
                o[2] = (l + ((116130 * cb + 32768) >> 16)).clamp(0, 255) as u8;
            }
        }
        out
    }

    /// A smaller picture made of pieces spread over the plain and the busy parts.
    pub fn sample(&self, side: usize, across: usize, down: usize) -> Option<Planes> {
        let (cols, rows) = (self.width / side, self.height / side);
        if cols * rows <= across * down || self.planes.iter().any(|p| p.h > self.planes[0].h || p.v > self.planes[0].v) {
            return None;
        }
        let y = &self.planes[0];
        let mut tiles: Vec<(u64, usize, usize)> = Vec::with_capacity(cols * rows);
        for r in 0..rows {
            for c in 0..cols {
                let mut busy = 0u64;
                for j in (r * side..(r + 1) * side).step_by(8) {
                    let row = &y.data[j * y.stride + c * side..][..side];
                    busy += row.windows(2).map(|w| w[0].abs_diff(w[1]) as u64).sum::<u64>();
                }
                tiles.push((busy, c, r));
            }
        }
        tiles.sort_unstable();
        let n = across * down;
        let chosen: Vec<(usize, usize)> = (0..n).map(|i| tiles[i * (tiles.len() - 1) / (n - 1)]).map(|t| (t.1, t.2)).collect();
        let planes = self
            .planes
            .iter()
            .map(|p| {
                let (w, h) = (side * p.h / y.h, side * p.v / y.v);
                let mut data = vec![0u8; w * across * h * down];
                for (i, (c, r)) in chosen.iter().enumerate() {
                    for j in 0..h {
                        let from = (r * h + j) * p.stride + c * w;
                        let to = ((i / across) * h + j) * w * across + (i % across) * w;
                        data[to..to + w].copy_from_slice(&p.data[from..from + w]);
                    }
                }
                Plane { h: p.h, v: p.v, stride: w * across, rows: h * down, data }
            })
            .collect();
        Some(Planes { width: side * across, height: side * down, planes })
    }
}
