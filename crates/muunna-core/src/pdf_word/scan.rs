//! What a page draws: letters, lines, coloured areas, pictures, and the rest.

use super::blocks::Layout;
use crate::doc::{Picture, text};
use crate::{Error, Result, pdf};
use hayro::hayro_interpret::{self as hi, TransformExt, font::Glyph, font::GlyphRun, hayro_cmap::BfString};
use hayro::hayro_syntax::Pdf;
use hayro::hayro_syntax::object::{Array, Dict};
use hayro::kurbo::{Affine, BezPath, PathEl, Point, Rect, Shape};
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

#[derive(Clone, Debug)]
pub struct Letter {
    pub text: String,
    pub x0: f64,
    pub x1: f64,
    /// Base line.
    pub y: f64,
    pub size: f64,
    pub font: usize,
    pub color: [u8; 3],
    pub op: u32,
    /// Written under a scanned page, to be searched and not seen.
    pub hidden: bool,
}

#[derive(Clone, Debug, PartialEq, Default)]
pub struct FontInfo {
    pub name: String,
    pub bold: bool,
    pub italic: bool,
    pub serif: bool,
    pub mono: bool,
}

/// A straight line, across or down.
#[derive(Clone, Copy, Debug)]
pub struct Rule {
    pub across: bool,
    pub at: f64,
    pub from: f64,
    pub to: f64,
    pub width: f64,
    pub color: [u8; 3],
    pub dashed: bool,
    pub op: u32,
}

/// A rectangle filled with one colour.
#[derive(Clone, Copy, Debug)]
pub struct Area {
    pub r: Rect,
    pub color: [u8; 3],
    pub alpha: f32,
    pub op: u32,
}

#[derive(Clone, Copy, Debug)]
pub struct Pic {
    pub r: Rect,
    pub id: usize,
    pub op: u32,
}

#[derive(Default)]
pub struct Sheet {
    pub w: f64,
    pub h: f64,
    pub glyphs: Vec<Letter>,
    pub rules: Vec<Rule>,
    pub areas: Vec<Area>,
    pub pics: Vec<Pic>,
    /// Drawn only as a picture.
    pub rest: Vec<(Rect, u32)>,
    pub links: Vec<(Rect, Arc<str>)>,
    /// The area of all its pictures, whatever becomes of them.
    pub covered: f64,
}

#[derive(Default)]
pub struct Book {
    pub pages: Vec<Sheet>,
    pub fonts: Vec<FontInfo>,
    pub images: Vec<Picture>,
    pub title: Option<String>,
    pub author: Option<String>,
}

impl Book {
    /// Pictures of pages, without a single letter.
    pub fn is_scan(&self) -> bool {
        self.pages.iter().all(|p| p.glyphs.iter().all(|g| g.text.trim().is_empty())) && self.pages.iter().any(|p| p.covered > p.w * p.h / 2.0)
    }
}

struct Eye<'b> {
    sheet: Sheet,
    fonts: &'b mut Vec<FontInfo>,
    images: &'b mut Vec<Picture>,
    seen: &'b mut HashMap<u128, Option<usize>>,
    page: Rect,
    clips: Vec<Rect>,
    /// Depth of the groups that are half transparent or masked.
    veiled: Vec<bool>,
    op: u32,
}

impl Eye<'_> {
    fn next(&mut self) -> u32 {
        self.op += 1;
        self.op - 1
    }

    fn clip(&self) -> Rect {
        self.clips.last().copied().unwrap_or(self.page)
    }

    fn veil(&self) -> bool {
        self.veiled.iter().any(|v| *v)
    }

    fn other(&mut self, r: Rect, op: u32) {
        let r = r.intersect(self.clip());
        if r.width() > 0.05 && r.height() > 0.05 {
            self.sheet.rest.push((r, op));
        }
    }
}

fn paint(p: &hi::Paint) -> Option<([u8; 3], f32)> {
    let hi::Paint::Color(c) = p else { return None };
    let [r, g, b, a] = c.to_rgba().to_rgba8();
    Some(([r, g, b], a as f32 / 255.0))
}

/// The corners of a path that is a rectangle along the page.
fn rectangle(p: &BezPath) -> Option<Rect> {
    let mut pts: Vec<Point> = Vec::new();
    for e in p.elements() {
        match *e {
            PathEl::MoveTo(a) if pts.is_empty() => pts.push(a),
            PathEl::LineTo(a) => pts.push(a),
            PathEl::ClosePath => {}
            _ => return None,
        }
    }
    if pts.len() == 5 && (pts[0] - pts[4]).hypot() < 0.01 {
        pts.pop();
    }
    if pts.len() != 4 {
        return None;
    }
    let close = |a: f64, b: f64| (a - b).abs() < 0.05;
    let ok = (0..4).all(|i| {
        let (a, b) = (pts[i], pts[(i + 1) % 4]);
        close(a.x, b.x) || close(a.y, b.y)
    });
    let r = Rect::from_points(pts[0], pts[2]);
    (ok && close(r.width(), (pts[1].x - pts[0].x).abs().max((pts[2].x - pts[1].x).abs()))).then_some(r)
}

impl<'a> hi::Device<'a> for Eye<'_> {
    fn draw_path(&mut self, path: &BezPath, props: hi::DrawProps<'a>, mode: &hi::DrawMode) {
        let op = self.next();
        let t = props.transform;
        let plain = props.soft_mask.is_none() && matches!(props.blend_mode, hi::BlendMode::Normal) && !self.veil();
        let color = paint(&props.paint).filter(|_| plain);
        let clip = self.clip();
        let whole = t * path.clone();
        let bounds = whole.bounding_box();
        match (mode, color) {
            (hi::DrawMode::Invisible, _) => {}
            (hi::DrawMode::Fill(_), Some((color, alpha))) if path.elements().len() <= 6 => match rectangle(&whole) {
                Some(r) => {
                    let r = r.intersect(clip);
                    let (w, h) = (r.width(), r.height());
                    if w <= 0.0 || h <= 0.0 {
                        return;
                    }
                    if h <= 3.0 && w > 2.0 * h && w > 3.0 && alpha > 0.99 {
                        self.sheet.rules.push(Rule { across: true, at: r.center().y, from: r.x0, to: r.x1, width: h, color, dashed: false, op });
                    } else if w <= 3.0 && h > 2.0 * w && h > 3.0 && alpha > 0.99 {
                        self.sheet.rules.push(Rule { across: false, at: r.center().x, from: r.y0, to: r.y1, width: w, color, dashed: false, op });
                    } else {
                        self.sheet.areas.push(Area { r, color, alpha, op });
                    }
                }
                None => self.other(bounds, op),
            },
            (hi::DrawMode::Stroke(s), Some((color, alpha))) if path.elements().len() <= 6 && alpha > 0.99 => {
                let k = t.determinant().abs().sqrt();
                let width = (s.line_width as f64 * k).max(0.4);
                let dashed = !s.dash_array.is_empty();
                let mut found = Vec::new();
                let (mut start, mut last) = (Point::ZERO, Point::ZERO);
                for el in whole.elements() {
                    let (from, to) = match *el {
                        PathEl::MoveTo(p) => {
                            start = p;
                            last = p;
                            continue;
                        }
                        PathEl::LineTo(p) => (last, p),
                        PathEl::ClosePath => (last, start),
                        _ => {
                            self.other(bounds.inflate(width, width), op);
                            return;
                        }
                    };
                    last = to;
                    let (dx, dy) = ((to.x - from.x).abs(), (to.y - from.y).abs());
                    if dx < 0.05 && dy < 0.05 {
                        continue;
                    }
                    if dy < 0.05 {
                        let (a, b) = (from.x.min(to.x).max(clip.x0), from.x.max(to.x).min(clip.x1));
                        if b > a && from.y >= clip.y0 - 0.5 && from.y <= clip.y1 + 0.5 {
                            found.push(Rule { across: true, at: from.y, from: a, to: b, width, color, dashed, op });
                        }
                    } else if dx < 0.05 {
                        let (a, b) = (from.y.min(to.y).max(clip.y0), from.y.max(to.y).min(clip.y1));
                        if b > a && from.x >= clip.x0 - 0.5 && from.x <= clip.x1 + 0.5 {
                            found.push(Rule { across: false, at: from.x, from: a, to: b, width, color, dashed, op });
                        }
                    } else {
                        self.other(bounds.inflate(width, width), op);
                        return;
                    }
                }
                self.sheet.rules.extend(found);
            }
            (hi::DrawMode::Stroke(s) | hi::DrawMode::FillAndStroke(_, s), _) => {
                let w = s.line_width as f64 * t.determinant().abs().sqrt();
                self.other(bounds.inflate(w, w), op);
            }
            _ => self.other(bounds, op),
        }
    }

    fn push_clip_path(&mut self, c: &hi::ClipPath) {
        let r = c.path.bounding_box().intersect(self.clip());
        self.clips.push(Rect::new(r.x0, r.y0, r.x1.max(r.x0), r.y1.max(r.y0)));
    }
    fn pop_clip(&mut self) {
        self.clips.pop();
    }
    fn push_transparency_group(&mut self, opacity: f32, mask: Option<hi::SoftMask<'a>>, blend: hi::BlendMode, _: bool, _: bool) {
        self.veiled.push(opacity < 0.99 || mask.is_some() || !matches!(blend, hi::BlendMode::Normal));
    }
    fn pop_transparency_group(&mut self) {
        self.veiled.pop();
    }

    fn draw_glyph_run(&mut self, run: &GlyphRun<'_, 'a>, props: hi::DrawProps<'a>, mode: &hi::DrawMode) {
        let op = self.next();
        let hidden = matches!(mode, hi::DrawMode::Invisible);
        let color = paint(&props.paint).map_or([0; 3], |c| c.0);
        let mut font = None;
        let mut out: Vec<Letter> = Vec::new();
        let mut bad: Option<Rect> = None;
        for g in run.glyphs() {
            let info = match &**g {
                Glyph::Outline(o) => {
                    let look = o.font_look();
                    let data = o.font_data();
                    let name = Some(look.name.clone()).filter(|n| !n.is_empty()).or_else(|| data.as_ref().and_then(|d| d.postscript_name.clone())).unwrap_or_default();
                    let low = name.to_lowercase();
                    let has = |v: &[&str]| v.iter().any(|b| low.contains(b));
                    let tex = tex_name(&low);
                    let weight = look.weight.map(|w| w as u32).filter(|w| *w > 0).or(data.as_ref().and_then(|d| d.weight));
                    Some(FontInfo {
                        bold: has(&["bold", "black", "heavy", "-bd", "-medi"]) || tex.contains('b') || (weight.is_some_and(|w| w >= 600) && !has(&["semibold", "demi"])) || look.flags & (1 << 18) != 0,
                        italic: look.flags & 64 != 0 || data.as_ref().is_some_and(|d| d.is_italic) || has(&["italic", "oblique", "-ital", "-it"]) || tex.contains('i'),
                        mono: look.flags & 1 != 0 || data.as_ref().is_some_and(|d| d.is_monospace) || has(&["mono", "courier", "consol", "menlo"]) || tex.contains('t'),
                        serif: look.flags & 2 != 0 || data.as_ref().is_some_and(|d| d.is_serif) || tex.contains('r') || has(&["times", "roman", "georgia", "garamond", "serif"]) && !has(&["sans"]),
                        name,
                    })
                }
                Glyph::Type3(_) => None,
            };
            let t: Affine = props.transform * g.transform();
            let o = t * Point::ZERO;
            let up = t * Point::new(0.0, 1000.0) - o;
            let adv = match &**g {
                Glyph::Outline(g) => g.advance_width().unwrap_or(500.0),
                Glyph::Type3(g) => g.advance_width().unwrap_or(500.0),
            } as f64;
            let end = t * Point::new(adv, 0.0);
            let size = up.hypot();
            let text: String = match g.as_unicode() {
                Some(BfString::Char(c)) => c.to_string(),
                Some(BfString::String(s)) => s,
                None => String::new(),
            };
            let text: String = text.chars().filter(|c| !c.is_control() && (!('\u{e000}'..='\u{f8ff}').contains(c) || *c == '\u{f0b7}' || *c == '\u{f0a7}')).collect();
            // Letters as high as a hand are a drawing.
            let straight = size >= 0.5 && size < 150.0 && up.y < 0.0 && up.x.abs() < 0.35 * size && (end.y - o.y).abs() < 0.02 * size.max((end.x - o.x).abs()) && end.x >= o.x;
            let known = !text.is_empty() && !text.contains('\u{fffd}') && info.is_some();
            if !straight || !known {
                if text.trim().is_empty() && known {
                    continue;
                }
                let r = Rect::from_points(o, end).union_pt(o + up).union_pt(end + up).inflate(0.3 * size, 0.3 * size);
                bad = Some(bad.map_or(r, |b| b.union(r)));
                continue;
            }
            let mut info = info.unwrap();
            // Letters leaning by the matrix of the text.
            info.italic |= up.x > 0.1 * size;
            let id = match font {
                Some((i, _)) if self.fonts[i] == info => i,
                _ => {
                    let i = self.fonts.iter().position(|f| *f == info).unwrap_or_else(|| {
                        self.fonts.push(info);
                        self.fonts.len() - 1
                    });
                    font = Some((i, ()));
                    i
                }
            };
            if self.page.contains(o) && self.clip().inflate(1.0, size).contains(o) {
                out.push(Letter { text, x0: o.x, x1: end.x, y: o.y, size, font: id, color: if hidden { [0; 3] } else { color }, op, hidden });
            }
        }
        match bad {
            // All or nothing: a run is drawn whole in the picture behind.
            Some(r) if !hidden => {
                let r = out.iter().fold(r, |r, l| r.union(Rect::new(l.x0, l.y - l.size, l.x1, l.y + 0.3 * l.size)));
                self.other(r, op);
            }
            _ => self.sheet.glyphs.extend(out),
        }
    }

    fn draw_image(&mut self, image: hi::Image<'a, '_>, props: hi::ImageDrawProps<'a>) {
        let op = self.next();
        let (w, h) = match &image {
            hi::Image::Raster(r) => (r.width(), r.height()),
            hi::Image::Stencil(s) => (s.width(), s.height()),
        };
        let full = props.transform.transform_rect_bbox(Rect::new(0.0, 0.0, w as f64, h as f64));
        let area = full.intersect(self.clip());
        if area.width() < 0.5 || area.height() < 0.5 {
            return;
        }
        self.sheet.covered += area.area();
        let c = props.transform.as_coeffs();
        let upright = c[1].abs() < 0.001 && c[2].abs() < 0.001 && c[0] > 0.0 && c[3] > 0.0;
        let cut = (full.area() - area.area()) > 0.01 * full.area();
        let plain = upright && !cut && props.soft_mask.is_none() && matches!(props.blend_mode, hi::BlendMode::Normal) && !self.veil() && area.width() >= 4.0 && area.height() >= 4.0;
        let hi::Image::Raster(r) = image else {
            self.other(area, op);
            return;
        };
        if !plain {
            self.other(area, op);
            return;
        }
        let key = hi::CacheKey::cache_key(&r);
        let known = self.seen.get(&key).copied();
        let id = known.unwrap_or_else(|| {
            let mut out = None;
            r.with_rgba(|data, alpha| out = pdf::encode(data, alpha), None);
            let id = out.and_then(Picture::load).map(|p| {
                self.images.push(p);
                self.images.len() - 1
            });
            self.seen.insert(key, id);
            id
        });
        match id {
            Some(id) => self.sheet.pics.push(Pic { r: area, id, op }),
            None => self.other(area, op),
        }
    }
}

/// The drawings and photos of a scanned page: what is inked and holds no recognised word.
fn cuttings(whole: &Picture, at: Rect, words: &[Letter]) -> Vec<(Rect, Picture)> {
    const CELL: f64 = 6.0;
    let Ok(img) = image::load_from_memory(&whole.data) else { return Vec::new() };
    let gray = img.to_luma8();
    let (kx, ky) = (img.width() as f64 / at.width(), img.height() as f64 / at.height());
    let (cols, rows) = ((at.width() / CELL).ceil() as usize, (at.height() / CELL).ceil() as usize);
    if cols * rows == 0 || cols * rows > 200_000 {
        return Vec::new();
    }
    // Share of dark points in every cell.
    let mut ink = vec![false; cols * rows];
    for r in 0..rows {
        for c in 0..cols {
            let (x0, y0) = ((c as f64 * CELL * kx) as u32, (r as f64 * CELL * ky) as u32);
            let (x1, y1) = ((((c + 1) as f64 * CELL * kx) as u32).min(img.width()), (((r + 1) as f64 * CELL * ky) as u32).min(img.height()));
            let (mut dark, mut all) = (0, 0);
            for y in (y0..y1).step_by(2) {
                for x in (x0..x1).step_by(2) {
                    dark += u32::from(gray.get_pixel(x, y).0[0] < 140);
                    all += 1;
                }
            }
            ink[r * cols + c] = dark * 14 > all.max(1);
        }
    }
    for l in words {
        let (x0, x1) = ((l.x0 - at.x0 - 2.0) / CELL, (l.x1 - at.x0 + 2.0) / CELL);
        let (y0, y1) = ((l.y - at.y0 - 1.1 * l.size) / CELL, (l.y - at.y0 + 0.4 * l.size) / CELL);
        for r in y0.floor().max(0.0) as usize..(y1.ceil().max(0.0) as usize).min(rows) {
            for c in x0.floor().max(0.0) as usize..(x1.ceil().max(0.0) as usize).min(cols) {
                ink[r * cols + c] = false;
            }
        }
    }
    let mut out = Vec::new();
    let mut seen = vec![false; ink.len()];
    for start in 0..ink.len() {
        if !ink[start] || seen[start] {
            continue;
        }
        let (mut c0, mut c1, mut r0, mut r1, mut n) = (cols, 0, rows, 0, 0);
        let mut todo = vec![start];
        seen[start] = true;
        while let Some(i) = todo.pop() {
            let (r, c) = (i / cols, i % cols);
            (c0, c1, r0, r1, n) = (c0.min(c), c1.max(c), r0.min(r), r1.max(r), n + 1);
            for y in r.saturating_sub(2)..(r + 3).min(rows) {
                for x in c.saturating_sub(2)..(c + 3).min(cols) {
                    let k = y * cols + x;
                    if ink[k] && !seen[k] {
                        seen[k] = true;
                        todo.push(k);
                    }
                }
            }
        }
        let (w, h) = ((c1 - c0 + 1) as f64 * CELL, (r1 - r0 + 1) as f64 * CELL);
        // Shadows along the edges and specks of dust stay out.
        let edge = c0 == 0 || r0 == 0 || c1 + 1 == cols || r1 + 1 == rows;
        let full = n as f64 * CELL * CELL / (w * h);
        if w < 40.0 || h < 40.0 || full < 0.3 || (edge && (w < 90.0 || h < 90.0)) || w * h > 0.9 * at.area() {
            continue;
        }
        let r = Rect::new(at.x0 + c0 as f64 * CELL, at.y0 + r0 as f64 * CELL, at.x0 + c0 as f64 * CELL + w, at.y0 + r0 as f64 * CELL + h).intersect(at);
        let (x, y) = (((r.x0 - at.x0) * kx) as u32, ((r.y0 - at.y0) * ky) as u32);
        let cut = img.crop_imm(x, y, (r.width() * kx) as u32, (r.height() * ky) as u32);
        let mut png = std::io::Cursor::new(Vec::new());
        if cut.width() > 0 && cut.height() > 0 && cut.write_to(&mut png, image::ImageFormat::Png).is_ok() {
            out.push((r, Picture { width: cut.width(), height: cut.height(), data: Arc::new(png.into_inner()), ext: "png" }));
        }
    }
    if out.len() > 12 { Vec::new() } else { out }
}

/// Word knows no page above 22 inches: larger ones are made smaller.
fn fit(w: f32, h: f32) -> f64 {
    (1584.0 / w.max(h) as f64).min(1.0)
}

/// Character recognition guesses a size for every word: the lines of a text get the same one.
fn even(v: &mut [Letter], font: usize) {
    let mut count: HashMap<u32, usize> = HashMap::new();
    let key = |s: f64| (s * 2.0).round() as u32;
    // One size for each row, the middle one.
    let mut order: Vec<usize> = (0..v.len()).collect();
    order.sort_by(|a, b| v[*a].y.total_cmp(&v[*b].y));
    let mut i = 0;
    while i < order.len() {
        let mut j = i + 1;
        while j < order.len() && v[order[j]].y - v[order[j - 1]].y < 0.15 * v[order[i]].size {
            j += 1;
        }
        let mut sizes: Vec<f64> = order[i..j].iter().map(|k| v[*k].size).collect();
        sizes.sort_by(f64::total_cmp);
        let size = sizes[sizes.len() / 2];
        for k in &order[i..j] {
            v[*k].size = size;
            v[*k].font = font;
            *count.entry(key(size)).or_default() += 1;
        }
        i = j;
    }
    // Then the usual sizes attract the ones around them.
    let near = |k: u32| count.iter().filter(|(o, _)| o.abs_diff(k) as f64 <= 0.15 * k as f64).max_by_key(|(o, n)| (**n, **o)).map_or(k, |o| *o.0);
    for l in v {
        l.size = near(key(l.size)) as f64 / 2.0;
    }
}

pub fn scan(file: &Pdf, cancelled: &(dyn Fn() -> bool + Sync)) -> Result<Book> {
    let mut book = Book::default();
    let meta = |b: &Option<Box<[u8]>>| {
        b.as_ref()
            .map(|b| match b.strip_prefix(b"\xfe\xff") {
                Some(u) => encoding_rs::UTF_16BE.decode_without_bom_handling(u).0.into_owned(),
                None => text::decode(b),
            })
            .filter(|s| !s.trim().is_empty())
    };
    book.title = meta(&file.metadata().title);
    book.author = meta(&file.metadata().author);
    let cache = hi::InterpreterCache::new();
    let mut seen = HashMap::new();
    for page in file.pages().iter() {
        if cancelled() {
            return Err(Error::Cancelled);
        }
        let (w, h) = page.render_dimensions();
        let f = fit(w, h);
        let (w, h) = (w as f64 * f, h as f64 * f);
        let area = Rect::new(0.0, 0.0, w, h);
        let transform = Affine::scale(f) * page.initial_transform(true).to_kurbo();
        let mut ctx = hi::Context::new(transform, area, &cache, page.xref(), hi::InterpreterSettings::default());
        let mut eye = Eye {
            sheet: Sheet { w, h, ..Default::default() },
            fonts: &mut book.fonts,
            images: &mut book.images,
            seen: &mut seen,
            page: area,
            clips: Vec::new(),
            veiled: Vec::new(),
            op: 0,
        };
        hi::interpret_page(page, &mut ctx, &mut eye);
        let mut sheet = eye.sheet;
        for a in page.raw().get::<Array<'_>>("Annots").iter().flat_map(|a| a.iter::<Dict<'_>>()) {
            let uri = a.get::<Dict<'_>>("A").and_then(|d| d.get::<hayro::hayro_syntax::object::String<'_>>("URI"));
            let rect = a.get::<hayro::hayro_syntax::object::Rect>("Rect");
            if let (Some(u), Some(r)) = (uri, rect) {
                let r = transform.transform_rect_bbox(Rect::new(r.x0, r.y0, r.x1, r.y1));
                sheet.links.push((r, Arc::from(text::decode(u.as_ref()).as_str())));
            }
        }
        let hidden = sheet.glyphs.iter().filter(|g| g.hidden).count();
        if hidden * 2 > sheet.glyphs.len() && hidden > 60 {
            // A scan that already went through character recognition: the text replaces the picture.
            let (whole, small): (Vec<Pic>, Vec<Pic>) = sheet.pics.drain(..).partition(|p| p.r.area() >= 0.7 * area.area());
            sheet.pics = small;
            for p in whole {
                for (r, picture) in cuttings(&book.images[p.id], p.r, &sheet.glyphs) {
                    book.images.push(picture);
                    sheet.pics.push(Pic { r, id: book.images.len() - 1, op: p.op });
                }
            }
            let font = FontInfo { serif: true, ..Default::default() };
            let id = book.fonts.iter().position(|f| *f == font).unwrap_or_else(|| {
                book.fonts.push(font);
                book.fonts.len() - 1
            });
            even(&mut sheet.glyphs, id);
        } else {
            sheet.glyphs.retain(|g| !g.hidden);
        }
        // White laid on white paper.
        let first = |r: Rect, op: u32, s: &Sheet| {
            !s.areas.iter().any(|a| a.op < op && a.color != [255; 3] && !a.r.intersect(r).is_zero_area())
                && !s.pics.iter().any(|p| p.op < op && !p.r.intersect(r).is_zero_area())
                && !s.rest.iter().any(|p| p.1 < op && !p.0.intersect(r).is_zero_area())
        };
        let blank: HashSet<u32> = sheet.areas.iter().filter(|a| a.color.iter().all(|c| *c > 253) && first(a.r, a.op, &sheet)).map(|a| a.op).collect();
        sheet.areas.retain(|a| !blank.contains(&a.op));
        book.pages.push(sheet);
    }
    Ok(book)
}

/// Draws what has no equivalent in Word as pictures, one for each group of neighbours.
pub fn backgrounds(file: &Pdf, book: &mut Book, layout: &mut Layout, cancelled: &(dyn Fn() -> bool + Sync)) -> Result<()> {
    use rayon::prelude::*;
    const DPI: f64 = 220.0;
    let k = DPI / 72.0;
    let jobs: Vec<(usize, Vec<Rect>, HashSet<u32>)> = layout
        .pages
        .iter()
        .enumerate()
        .filter(|(_, p)| !p.figs.is_empty())
        .map(|(i, p)| (i, p.figs.iter().map(|f| f.r).collect(), p.figs.iter().flat_map(|f| f.ops.iter().copied()).collect()))
        .collect();
    let made: Vec<(usize, usize, Picture)> = jobs
        .into_par_iter()
        .map(|(i, groups, ops)| -> Result<Vec<(usize, usize, Picture)>> {
            if cancelled() {
                return Err(Error::Cancelled);
            }
            let page = &file.pages()[i];
            let (w, h) = page.render_dimensions();
            let f = fit(w, h);
            let zoom = (k * f).min(8000.0 / w.max(h) as f64);
            let cache = hayro::RenderCache::new();
            let pix = hayro::render_some(page, &cache, &hi::InterpreterSettings::default(), zoom as f32, &|n| ops.contains(&n));
            // From the places in the Word page to the points of the picture.
            let k = zoom / f;
            let (pw, ph) = (pix.width() as u32, pix.height() as u32);
            let data = pix.data();
            let plain = |v: u8, a: u8| if a == 0 { 0 } else { ((v as u32 * 255 + a as u32 / 2) / a as u32).min(255) as u8 };
            let mut out = Vec::new();
            for (n, g) in groups.into_iter().enumerate() {
                let (x0, y0) = (((g.x0 * k).floor().max(0.0)) as u32, ((g.y0 * k).floor().max(0.0)) as u32);
                let (x1, y1) = (((g.x1 * k).ceil() as u32).min(pw), ((g.y1 * k).ceil() as u32).min(ph));
                if x1 <= x0 || y1 <= y0 {
                    continue;
                }
                let mut seen = false;
                let img = image::RgbaImage::from_fn(x1 - x0, y1 - y0, |x, y| {
                    let c = &data[((y + y0) * pw + x + x0) as usize];
                    let (r, g, b) = (plain(c.r, c.a), plain(c.g, c.a), plain(c.b, c.a));
                    seen |= c.a > 2 && (r < 253 || g < 253 || b < 253);
                    image::Rgba([r, g, b, c.a])
                });
                if !seen {
                    continue;
                }
                let mut png = std::io::Cursor::new(Vec::new());
                let coder = image::codecs::png::PngEncoder::new_with_quality(&mut png, image::codecs::png::CompressionType::Fast, image::codecs::png::FilterType::Adaptive);
                if img.write_with_encoder(coder).is_err() {
                    continue;
                }
                out.push((i, n, Picture { width: img.width(), height: img.height(), data: Arc::new(png.into_inner()), ext: "png" }));
            }
            Ok(out)
        })
        .collect::<Result<Vec<_>>>()?
        .into_iter()
        .flatten()
        .collect();
    for (i, n, p) in made {
        book.images.push(p);
        layout.pages[i].figs[n].pic = Some(book.images.len() - 1);
    }
    Ok(())
}

/// The families that TeX names in a short way: r for roman, b bold, i italic, t typewriter, s sans.
fn tex_name(low: &str) -> &'static str {
    let n = low.split_once('+').map_or(low, |n| n.1);
    let Some(n) = ["cm", "sf", "ec", "lm", "tc"].iter().find_map(|p| n.strip_prefix(p)) else { return "" };
    let n = n.trim_end_matches(|c: char| c.is_ascii_digit());
    match n {
        "r" | "rm" | "csc" | "cc" | "sy" | "ex" | "mr" | "roman-regular" | "roman" => "r",
        "bx" | "b" | "bsy" | "bxsl" | "roman-bold" => "rb",
        "ti" | "sl" | "mi" | "it" | "roman-italic" => "ri",
        "bxti" | "bi" | "mib" => "rbi",
        "tt" | "mono-regular" => "t",
        "ss" | "sans-regular" => "s",
        "ssbx" | "sx" | "sans-bold" => "sb",
        "si" | "ssi" => "si",
        _ => "",
    }
}
