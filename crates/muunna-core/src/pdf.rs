//! PDF input: page rendering, and rebuilding a flowing document from positioned glyphs.

use crate::doc::*;
use crate::{Error, Result, invalid};
use hayro::hayro_interpret::{self as hi, TransformExt, font::Glyph, font::GlyphRun, hayro_cmap::BfString};
use hayro::hayro_syntax::object::{Array, Dict};
use hayro::hayro_syntax::{DecryptionError, LoadPdfError, Pdf};
use hayro::kurbo::{Affine, BezPath, PathEl, Point, Rect, Shape};
use std::collections::HashMap;
use std::sync::Arc;

pub fn open(data: Vec<u8>) -> Result<Pdf> {
    Pdf::new(data).map_err(|e| match e {
        LoadPdfError::Decryption(DecryptionError::PasswordProtected) => Error::Encrypted,
        e => invalid(format!("{e:?}")),
    })
}

/// Renders the pages at `dpi`, in parallel, handing each one to `sink` with its index.
pub fn render_pages<F>(pdf: &Pdf, dpi: f32, cancelled: &(dyn Fn() -> bool + Sync), sink: F) -> Result<()>
where
    F: Fn(usize, image::RgbaImage) -> Result<()> + Sync,
{
    render_some(pdf, &(0..pdf.pages().len()).collect::<Vec<_>>(), dpi, cancelled, sink)
}

pub fn render_some<F>(pdf: &Pdf, wanted: &[usize], dpi: f32, cancelled: &(dyn Fn() -> bool + Sync), sink: F) -> Result<()>
where
    F: Fn(usize, image::RgbaImage) -> Result<()> + Sync,
{
    use rayon::prelude::*;
    let count = wanted.len();
    let threads = rayon::current_num_threads().max(1);
    // Neighbouring pages share fonts, so each worker takes a run of pages and keeps its cache.
    let chunk = count.div_ceil(threads * 2).max(1);
    wanted.par_chunks(chunk).try_for_each(|pages| {
        let cache = hayro::RenderCache::new();
        for &i in pages {
            if cancelled() {
                return Err(Error::Cancelled);
            }
            let page = &pdf.pages()[i];
            let (w, h) = page.render_dimensions();
            // Posters are scaled down rather than exhausting the memory.
            let scale = (dpi / 72.0).min(12000.0 / w.max(h).max(1.0));
            let settings = hayro::PixmapSettings {
                x_scale: scale,
                y_scale: scale,
                bg_color: hayro::vello_cpu::color::palette::css::WHITE,
            };
            let pix = hayro::render(page, &cache, &interpreter(), &hayro::RenderSettings::default(), &settings);
            let (w, h) = (pix.width() as u32, pix.height() as u32);
            let data: Vec<u8> = pix.data_as_u8_slice().to_vec();
            let img = image::RgbaImage::from_raw(w, h, data).ok_or_else(|| invalid("page size"))?;
            sink(i, img)?;
        }
        Ok(())
    })
}

fn interpreter() -> hi::InterpreterSettings {
    hi::InterpreterSettings::default()
}

#[derive(Clone, Debug)]
struct Char {
    text: String,
    x0: f64,
    x1: f64,
    y: f64,
    size: f64,
    style: u16,
    page_order: usize,
}

#[derive(Clone, Debug, PartialEq, Default)]
struct Look {
    bold: bool,
    italic: bool,
    mono: bool,
    color: [u8; 3],
}

struct Extract<'d> {
    chars: Vec<Char>,
    looks: Vec<Look>,
    /// Ruling lines: (is horizontal, position, start, end).
    rules: Vec<(bool, f64, f64, f64)>,
    pics: Vec<(Rect, usize)>,
    doc: &'d mut Document,
    seen: &'d mut HashMap<u128, Option<usize>>,
    page: Rect,
}

impl Extract<'_> {
    fn rule(&mut self, r: Rect) {
        let (w, h) = (r.width().abs(), r.height().abs());
        if h <= 2.5 && w > 8.0 {
            self.rules.push((true, r.center().y, r.min_x(), r.max_x()));
        } else if w <= 2.5 && h > 5.0 {
            self.rules.push((false, r.center().x, r.min_y(), r.max_y()));
        }
    }
}

impl<'a> hi::Device<'a> for Extract<'_> {
    fn draw_path(&mut self, path: &BezPath, props: hi::DrawProps<'a>, mode: &hi::DrawMode) {
        if path.elements().len() > 400 {
            return;
        }
        let t = props.transform;
        match mode {
            hi::DrawMode::Fill(_) => {
                let r = (t * path.clone()).bounding_box();
                self.rule(r);
                // Shaded cells drawn as rectangles do not make a table by themselves.
            }
            hi::DrawMode::Stroke(_) | hi::DrawMode::FillAndStroke(..) => {
                let (mut start, mut last) = (Point::ZERO, Point::ZERO);
                for el in path.elements() {
                    let (from, to) = match *el {
                        PathEl::MoveTo(p) => {
                            start = p;
                            last = p;
                            continue;
                        }
                        PathEl::LineTo(p) => (last, p),
                        PathEl::ClosePath => (last, start),
                        PathEl::QuadTo(_, p) | PathEl::CurveTo(_, _, p) => {
                            last = p;
                            continue;
                        }
                    };
                    last = to;
                    self.rule(Rect::from_points(t * from, t * to));
                }
            }
            hi::DrawMode::Invisible => {}
        }
    }
    fn push_clip_path(&mut self, _: &hi::ClipPath) {}
    fn push_transparency_group(&mut self, _: f32, _: Option<hi::SoftMask<'a>>, _: hi::BlendMode, _: bool, _: bool) {}
    fn pop_clip(&mut self) {}
    fn pop_transparency_group(&mut self) {}

    fn draw_glyph_run(&mut self, run: &GlyphRun<'_, 'a>, props: hi::DrawProps<'a>, _: &hi::DrawMode) {
        let color = match &props.paint {
            hi::Paint::Color(c) => {
                let [r, g, b, _] = c.to_rgba().to_rgba8();
                [r, g, b]
            }
            _ => [0; 3],
        };
        let mut look = Look { color, ..Default::default() };
        if let Some(Glyph::Outline(g)) = run.glyphs().first().map(|g| &**g)
            && let Some(f) = g.font_data()
        {
            let name = f.postscript_name.as_deref().unwrap_or("").to_lowercase();
            look.bold = f.weight.is_some_and(|w| w >= 600) || ["bold", "black", "heavy", "cmbx", "-bd"].iter().any(|b| name.contains(b));
            look.italic = f.is_italic || name.contains("italic") || name.contains("oblique") || name.contains("cmti");
            look.mono = f.is_monospace || ["mono", "courier", "consol", "menlo", "cmtt"].iter().any(|m| name.contains(m));
        }
        let style = match self.looks.iter().position(|l| *l == look) {
            Some(i) => i,
            None => {
                self.looks.push(look);
                self.looks.len() - 1
            }
        } as u16;
        for g in run.glyphs() {
            let text = match g.as_unicode() {
                Some(BfString::Char(c)) => c.to_string(),
                Some(BfString::String(s)) => s,
                None => continue,
            };
            let text: String = text.chars().filter(|c| !c.is_control() && !('\u{e000}'..='\u{f8ff}').contains(c) || *c == '\u{f0b7}').collect();
            if text.is_empty() {
                continue;
            }
            let t: Affine = props.transform * g.transform();
            let o = t * Point::ZERO;
            let up = t * Point::new(0.0, 1000.0) - o;
            let adv = match &**g {
                Glyph::Outline(g) => g.advance_width().unwrap_or(500.0),
                Glyph::Type3(g) => g.advance_width().unwrap_or(500.0),
            } as f64;
            let end = t * Point::new(adv, 0.0);
            let size = up.hypot();
            // Rotated text (watermarks, axis labels) has no place in a flowing document.
            if size < 0.5 || (end.y - o.y).abs() > 0.3 * (end.x - o.x).abs().max(0.2 * size) || !self.page.contains(o) {
                continue;
            }
            let order = self.chars.len();
            self.chars.push(Char { text, x0: o.x.min(end.x), x1: o.x.max(end.x), y: o.y, size, style, page_order: order });
        }
    }

    fn draw_image(&mut self, image: hi::Image<'a, '_>, props: hi::ImageDrawProps<'a>) {
        let hi::Image::Raster(r) = image else { return };
        let (w, h) = (r.width(), r.height());
        let area = props.transform.transform_rect_bbox(Rect::new(0.0, 0.0, w as f64, h as f64)).intersect(self.page);
        if area.width() < 12.0 || area.height() < 12.0 || w < 8 || h < 8 {
            return;
        }
        let key = hi::CacheKey::cache_key(&r);
        let known = self.seen.get(&key).copied();
        let id = known.unwrap_or_else(|| {
            let mut out = None;
            r.with_rgba(|data, alpha| out = encode(data, alpha), None);
            let id = out.and_then(|d| self.doc.add_image(d));
            self.seen.insert(key, id);
            id
        });
        if let Some(id) = id {
            self.pics.push((area, id));
        }
    }
}

/// Photos become JPEG, drawings and transparent pictures become PNG.
pub(crate) fn encode(data: hi::ImageData, alpha: Option<hi::LumaData>) -> Option<Vec<u8>> {
    let (w, h) = (data.width(), data.height());
    let img: image::DynamicImage = match data {
        hi::ImageData::Rgb(d) => image::RgbImage::from_raw(w, h, d.data)?.into(),
        hi::ImageData::Luma(d) => image::GrayImage::from_raw(w, h, d.data)?.into(),
    };
    let mut out = std::io::Cursor::new(Vec::new());
    if let Some(a) = alpha.filter(|a| a.data.iter().any(|v| *v != 255)) {
        let mask = image::GrayImage::from_raw(a.width, a.height, a.data)?;
        let mask = if (a.width, a.height) == (w, h) {
            mask
        } else {
            image::imageops::resize(&mask, w, h, image::imageops::FilterType::Triangle)
        };
        let mut rgba = img.to_rgba8();
        for (p, m) in rgba.pixels_mut().zip(mask.pixels()) {
            p.0[3] = m.0[0];
        }
        rgba.write_to(&mut out, image::ImageFormat::Png).ok()?;
        return Some(out.into_inner());
    }
    let rgb = img.to_rgb8();
    let mut colors = std::collections::HashSet::new();
    let step = (rgb.pixels().len() / 4096).max(1);
    colors.extend(rgb.pixels().step_by(step).map(|p| p.0));
    if colors.len() > 600 {
        return crate::image_conv::jpeg(&img, 90).ok();
    }
    img.write_to(&mut out, image::ImageFormat::Png).ok()?;
    Some(out.into_inner())
}

struct PageData {
    chars: Vec<Char>,
    looks: Vec<Look>,
    rules: Vec<(bool, f64, f64, f64)>,
    pics: Vec<(Rect, usize)>,
    links: Vec<(Rect, Arc<str>)>,
    height: f64,
}

/// Rebuilds paragraphs, headings, lists, tables and pictures from the page contents.
pub fn read(data: Vec<u8>, cancelled: &(dyn Fn() -> bool + Sync)) -> Result<Document> {
    let pdf = open(data)?;
    let mut doc = Document::default();
    let meta = |b: &Option<Box<[u8]>>| {
        b.as_ref()
            .map(|b| match b.strip_prefix(b"\xfe\xff") {
                Some(u) => encoding_rs::UTF_16BE.decode_without_bom_handling(u).0.into_owned(),
                None => text::decode(b),
            })
            .filter(|s| !s.trim().is_empty())
    };
    doc.meta.title = meta(&pdf.metadata().title);
    doc.meta.author = meta(&pdf.metadata().author);

    let cache = hi::InterpreterCache::new();
    let mut seen = HashMap::new();
    let mut pages = Vec::new();
    let mut covered = false;
    for page in pdf.pages().iter() {
        if cancelled() {
            return Err(Error::Cancelled);
        }
        let (w, h) = page.render_dimensions();
        let area = Rect::new(0.0, 0.0, w as f64, h as f64);
        let transform = page.initial_transform(true).to_kurbo();
        let mut ctx = hi::Context::new(transform, area, &cache, page.xref(), interpreter());
        let mut ex = Extract {
            chars: Vec::new(),
            looks: Vec::new(),
            rules: Vec::new(),
            pics: Vec::new(),
            doc: &mut doc,
            seen: &mut seen,
            page: area,
        };
        hi::interpret_page(page, &mut ctx, &mut ex);
        let mut links = Vec::new();
        for a in page.raw().get::<Array<'_>>("Annots").iter().flat_map(|a| a.iter::<Dict<'_>>()) {
            let uri = a.get::<Dict<'_>>("A").and_then(|d| d.get::<hayro::hayro_syntax::object::String<'_>>("URI"));
            let rect = a.get::<hayro::hayro_syntax::object::Rect>("Rect");
            if let (Some(u), Some(r)) = (uri, rect) {
                let r = transform.transform_rect_bbox(Rect::new(r.x0, r.y0, r.x1, r.y1));
                links.push((r, Arc::from(text::decode(u.as_ref()).as_str())));
            }
        }
        let (chars, looks, rules, mut pics) = (ex.chars, ex.looks, ex.rules, ex.pics);
        covered |= pics.iter().map(|p| p.0.area()).sum::<f64>() > area.area() / 2.0;
        if chars.len() > 100 {
            // A scan that already went through character recognition: the text replaces the picture.
            pics.retain(|(r, _)| r.area() < 0.8 * area.area());
        }
        if doc.meta.page.is_none() {
            let m = (w.min(h) * 0.1).clamp(36.0, 72.0);
            doc.meta.page = Some(Page { width: w, height: h, top: m, right: m, bottom: m, left: m });
        }
        pages.push(PageData { chars, looks, rules, pics, links, height: h as f64 });
    }
    // A scan has pictures only: they are kept, unless there is nothing at all.
    if pages.iter().all(|p| p.chars.is_empty() && p.pics.is_empty()) {
        return Err(Error::NoText);
    }
    doc.lost.scan = covered && pages.iter().all(|p| p.chars.iter().all(|c| c.text.trim().is_empty()));
    let body = body_size(&pages);
    doc.meta.size = Some((body * 2.0).round() as f32 / 2.0);
    layout::rebuild(&mut doc, pages, body);
    Ok(doc)
}

/// The most used size is the size of the running text.
fn body_size(pages: &[PageData]) -> f64 {
    let mut count: HashMap<i64, usize> = HashMap::new();
    for c in pages.iter().flat_map(|p| &p.chars) {
        *count.entry((c.size * 4.0).round() as i64).or_default() += c.text.len();
    }
    count.into_iter().max_by_key(|(k, n)| (*n, *k)).map_or(11.0, |(k, _)| k as f64 / 4.0)
}

mod layout {
    //! From glyphs to lines, from lines to columns, from columns to paragraphs.

    use super::*;

    /// Glyphs on the same baseline without a wide gap.
    #[derive(Clone)]
    struct Seg {
        chars: Vec<Char>,
        x0: f64,
        x1: f64,
        y: f64,
        size: f64,
        row: usize,
    }

    impl Seg {
        fn new(chars: Vec<Char>, row: usize) -> Seg {
            let size = {
                // The dominant size, so that a superscript does not shrink the line.
                let mut s: Vec<f64> = chars.iter().map(|c| c.size).collect();
                s.sort_by(f64::total_cmp);
                s[s.len() / 2]
            };
            let y = chars.iter().filter(|c| (c.size - size).abs() < 0.2 * size).map(|c| c.y).next().unwrap_or(chars[0].y);
            Seg {
                x0: chars.iter().map(|c| c.x0).fold(f64::MAX, f64::min),
                x1: chars.iter().map(|c| c.x1).fold(f64::MIN, f64::max),
                y,
                size,
                row,
                chars,
            }
        }
        fn top(&self) -> f64 {
            self.y - self.size * 0.8
        }
        fn bottom(&self) -> f64 {
            self.y + self.size * 0.22
        }
        fn text(&self) -> String {
            self.chars.iter().map(|c| c.text.as_str()).collect()
        }
    }

    enum Item {
        Line { seg: Seg, col: (f64, f64) },
        Table(Table),
        Pic(Rect, usize),
    }

    pub fn rebuild(doc: &mut Document, mut pages: Vec<PageData>, body: f64) {
        drop_running_heads(&mut pages);
        let mut heads: Vec<i64> = Vec::new();
        let mut parts: Vec<(Vec<Item>, Vec<Look>, Vec<(Rect, Arc<str>)>)> = Vec::new();
        for p in pages {
            let PageData { chars, looks, rules, pics, links, .. } = p;
            let mut items = Vec::new();
            let (tables, chars) = ruled_tables(chars, &rules, &looks, &links);
            let mut segs = rows(chars);
            let open = open_tables(&mut segs, &looks, &links);
            let mut floats: Vec<(Rect, Item)> = Vec::new();
            floats.extend(tables.into_iter().chain(open).map(|(r, t)| (r, Item::Table(t))));
            floats.extend(pics.into_iter().map(|(r, id)| (r, Item::Pic(r, id))));
            order(segs, floats, &mut items);
            parts.push((items, looks, links));
        }
        // Every size clearly above the running text is a heading level.
        for (items, ..) in &parts {
            for i in items {
                if let Item::Line { seg, .. } = i
                    && seg.size > body * 1.12
                    && seg.text().chars().any(char::is_alphabetic)
                {
                    let k = (seg.size * 2.0).round() as i64;
                    if !heads.iter().any(|h| (h - k).abs() <= 1) {
                        heads.push(k);
                    }
                }
            }
        }
        heads.sort_unstable_by(|a, b| b.cmp(a));
        let mut b = Builder { doc, heads, body, cur: None, lists: ListBuilder::default() };
        for (items, looks, links) in parts {
            b.page(items, &looks, &links);
        }
        b.flush();
    }

    /// Page numbers and repeated titles would otherwise interrupt the text on every page.
    fn drop_running_heads(pages: &mut [PageData]) {
        if pages.len() < 3 {
            return;
        }
        let key = |c: &Char, h: f64| -> Option<bool> {
            if c.y < h * 0.085 { Some(true) } else if c.y > h * 0.925 { Some(false) } else { None }
        };
        let text = |p: &PageData, top: bool| -> String {
            let s: String = p.chars.iter().filter(|c| key(c, p.height) == Some(top)).map(|c| c.text.as_str()).collect();
            s.chars().filter(|c| !c.is_ascii_digit() && !c.is_whitespace()).collect()
        };
        for top in [true, false] {
            let all: Vec<String> = pages.iter().map(|p| text(p, top)).collect();
            let mut count: HashMap<&str, usize> = HashMap::new();
            for t in &all {
                *count.entry(t).or_default() += 1;
            }
            // Books alternate left and right heads, hence a third of the pages.
            let need = (pages.len() / 3).max(2);
            let hit: Vec<bool> = all.iter().map(|t| t.len() < 120 && count[t.as_str()] >= need).collect();
            for (p, hit) in pages.iter_mut().zip(hit) {
                if hit {
                    let h = p.height;
                    p.chars.retain(|c| key(c, h) != Some(top));
                }
            }
        }
    }

    fn rows(mut chars: Vec<Char>) -> Vec<Seg> {
        // Spaces are recomputed from the gaps, because many files leave them out.
        chars.retain(|c| !c.text.trim().is_empty());
        // Fake bold draws the same glyph twice.
        chars.sort_by(|a, b| a.y.total_cmp(&b.y).then(a.x0.total_cmp(&b.x0)));
        let mut rows: Vec<Vec<Char>> = Vec::new();
        for c in chars {
            // Superscripts sit a little above the baseline of their row.
            let hit = rows.iter_mut().rev().take(6).find(|r| {
                let l = r.iter().max_by(|a, b| a.size.total_cmp(&b.size)).unwrap();
                let same = (c.y - l.y).abs() < 0.25 * c.size.min(l.size);
                let small = c.size.min(l.size) < 0.8 * c.size.max(l.size);
                let near = r.iter().any(|o| (c.x0 - o.x1).abs() < 0.4 * o.size.max(c.size) || (o.x0 - c.x1).abs() < 0.4 * o.size.max(c.size));
                same || (small && near && (c.y - l.y).abs() < 0.5 * c.size.max(l.size))
            });
            match hit {
                Some(r) => r.push(c),
                None => rows.push(vec![c]),
            }
        }
        let mut out = Vec::new();
        for (n, mut row) in rows.into_iter().enumerate() {
            row.sort_by(|a, b| a.x0.total_cmp(&b.x0).then(a.page_order.cmp(&b.page_order)));
            row.dedup_by(|a, b| a.text == b.text && (a.x0 - b.x0).abs() < 0.08 * a.size && (a.y - b.y).abs() < 0.1 * a.size);
            let mut cur: Vec<Char> = Vec::new();
            for c in row {
                if let Some(l) = cur.last() {
                    let size = l.size.max(c.size);
                    let gap = c.x0 - l.x1;
                    if gap > 1.15 * size {
                        out.push(Seg::new(std::mem::take(&mut cur), n));
                    } else if gap > 0.16 * size {
                        cur.push(space(l, &c));
                    }
                }
                cur.push(c);
            }
            if !cur.is_empty() {
                out.push(Seg::new(cur, n));
            }
        }
        out
    }

    fn space(l: &Char, r: &Char) -> Char {
        Char { text: " ".into(), x0: l.x1, x1: r.x0, y: l.y, size: l.size, style: if l.style == r.style { l.style } else { r.style }, page_order: 0 }
    }

    /// Visual order to reading order for lines written from right to left.
    fn logical(chars: Vec<Char>) -> Vec<Char> {
        let s: String = chars.iter().map(|c| c.text.as_str()).collect();
        if !s.chars().any(is_rtl) {
            return chars;
        }
        let rtl_line = mostly_rtl(&s);
        let strong_ltr = |c: &Char| c.text.chars().any(|c| (c.is_alphabetic() && !is_rtl(c)) || c.is_numeric());
        let neutral = |c: &Char| !c.text.chars().any(|c| c.is_alphanumeric());
        let mut v = chars;
        if !rtl_line {
            // Only the right-to-left words inside the line are reversed.
            let mut i = 0;
            while i < v.len() {
                if v[i].text.chars().any(is_rtl) {
                    let mut j = i;
                    while j + 1 < v.len() && (v[j + 1].text.chars().any(is_rtl) || (neutral(&v[j + 1]) && v[j + 1..].iter().find(|c| !neutral(c)).is_some_and(|c| c.text.chars().any(is_rtl)))) {
                        j += 1;
                    }
                    v[i..=j].reverse();
                    i = j;
                }
                i += 1;
            }
            return v;
        }
        v.reverse();
        let mut i = 0;
        while i < v.len() {
            if strong_ltr(&v[i]) {
                let mut j = i;
                while j + 1 < v.len() && (strong_ltr(&v[j + 1]) || (neutral(&v[j + 1]) && v[j + 1..].iter().find(|c| !neutral(c)).is_some_and(strong_ltr))) {
                    j += 1;
                }
                v[i..=j].reverse();
                i = j;
            }
            i += 1;
        }
        for c in &mut v {
            // Brackets are stored mirrored in visual order.
            c.text = match c.text.as_str() {
                "(" => ")".into(),
                ")" => "(".into(),
                "[" => "]".into(),
                "]" => "[".into(),
                "«" => "»".into(),
                "»" => "«".into(),
                _ => continue,
            };
        }
        v
    }

    pub(super) fn inlines(chars: Vec<Char>, size: f64, y: f64, looks: &[Look], links: &[(Rect, Arc<str>)], heading: bool) -> Vec<Inline> {
        let mut out = Vec::new();
        for c in logical(chars) {
            let l = &looks[c.style as usize];
            let raised = c.size < 0.85 * size && c.text != " ";
            let gray = l.color.iter().all(|v| *v < 60);
            let mid = Point::new((c.x0 + c.x1) / 2.0, c.y - c.size * 0.3);
            let link = links.iter().find(|(r, _)| r.contains(mid)).map(|(_, l)| l.clone());
            let style = Style {
                bold: l.bold && !heading,
                italic: l.italic,
                code: l.mono,
                sup: raised && c.y < y - 0.12 * size,
                sub: raised && c.y > y + 0.05 * size,
                color: (!gray && link.is_none() && l.color != [255; 3]).then_some(l.color),
                ..Default::default()
            };
            // A space takes the style of its neighbour to keep runs whole.
            if c.text == " "
                && let Some(Inline::Text { text, .. }) = out.last_mut()
            {
                text.push(' ');
                continue;
            }
            // Ligatures and Arabic presentation forms go back to plain letters.
            push_text(&mut out, &plain_letters(&c.text), &style, &link);
        }
        out
    }

    fn plain_letters(s: &str) -> String {
        s.chars()
            .map(|c| match c {
                'ﬀ' => "ff".to_string(),
                'ﬁ' => "fi".to_string(),
                'ﬂ' => "fl".to_string(),
                'ﬃ' => "ffi".to_string(),
                'ﬄ' => "ffl".to_string(),
                '\u{f0b7}' => "•".to_string(),
                c => c.to_string(),
            })
            .collect()
    }

    /// Text with recomputed spaces, for the inside of a table cell.
    fn cell(chars: Vec<Char>, looks: &[Look], links: &[(Rect, Arc<str>)]) -> Cell {
        let mut inl = Vec::new();
        let mut segs = rows(chars);
        segs.sort_by(|a, b| a.row.cmp(&b.row).then(a.x0.total_cmp(&b.x0)));
        for s in segs {
            if !inl.is_empty() {
                push_text(&mut inl, " ", &Style::default(), &None);
            }
            inl.extend(inlines(s.chars, s.size, s.y, looks, links, false));
        }
        Cell::new(vec![Block::para(inl)])
    }

    fn cluster(mut v: Vec<f64>, tol: f64) -> Vec<f64> {
        v.sort_by(f64::total_cmp);
        let mut out: Vec<f64> = Vec::new();
        for x in v {
            if out.last().is_none_or(|l| x - l > tol) {
                out.push(x);
            }
        }
        out
    }

    /// Tables drawn with lines: the grid gives the cells.
    fn ruled_tables(mut chars: Vec<Char>, rules: &[(bool, f64, f64, f64)], looks: &[Look], links: &[(Rect, Arc<str>)]) -> (Vec<(Rect, Table)>, Vec<Char>) {
        let mut out = Vec::new();
        if rules.len() > 6000 {
            return (out, chars);
        }
        // Lines that touch belong to the same table.
        let n = rules.len();
        let mut group: Vec<usize> = (0..n).collect();
        fn root(g: &mut [usize], mut i: usize) -> usize {
            while g[i] != i {
                g[i] = g[g[i]];
                i = g[i];
            }
            i
        }
        const T: f64 = 3.0;
        for i in 0..n {
            for j in i + 1..n {
                let (a, b) = (rules[i], rules[j]);
                let touch = if a.0 != b.0 {
                    a.1 >= b.2 - T && a.1 <= b.3 + T && b.1 >= a.2 - T && b.1 <= a.3 + T
                } else {
                    (a.1 - b.1).abs() < 1.0 && a.2 <= b.3 + T && b.2 <= a.3 + T
                };
                if touch {
                    let (x, y) = (root(&mut group, i), root(&mut group, j));
                    group[x] = y;
                }
            }
        }
        let mut sets: HashMap<usize, Vec<(bool, f64, f64, f64)>> = HashMap::new();
        for i in 0..n {
            let r = root(&mut group, i);
            sets.entry(r).or_default().push(rules[i]);
        }
        let mut sets: Vec<_> = sets.into_values().collect();
        sets.sort_by(|a, b| a[0].1.total_cmp(&b[0].1));
        for set in sets {
            let ys = cluster(set.iter().filter(|r| r.0).map(|r| r.1).collect(), 3.0);
            let xs = cluster(set.iter().filter(|r| !r.0).map(|r| r.1).collect(), 3.0);
            if ys.len() < 2 || xs.len() < 2 || (ys.len() - 1) * (xs.len() - 1) < 2 {
                continue;
            }
            let (rn, cn) = (ys.len() - 1, xs.len() - 1);
            let area = Rect::new(xs[0], ys[0], xs[cn], ys[rn]);
            let edge = |horizontal: bool, at: f64, from: f64, to: f64| {
                let mid = (from + to) / 2.0;
                set.iter().any(|r| r.0 == horizontal && (r.1 - at).abs() < 3.5 && r.2 <= mid && r.3 >= mid)
            };
            // Cells without a line between them are merged.
            let mut done = vec![vec![false; cn]; rn];
            let mut t = Table::default();
            let mut texts = 0;
            for y in 0..rn {
                let mut row = Vec::new();
                for x in 0..cn {
                    if done[y][x] {
                        continue;
                    }
                    let mut cs = 1;
                    while x + cs < cn && !done[y][x + cs] && !edge(false, xs[x + cs], ys[y], ys[y + 1]) {
                        cs += 1;
                    }
                    let mut rs = 1;
                    while y + rs < rn && (x..x + cs).all(|i| !done[y + rs][i] && !edge(true, ys[y + rs], xs[i], xs[i + 1])) {
                        rs += 1;
                    }
                    for r in &mut done[y..y + rs] {
                        r[x..x + cs].fill(true);
                    }
                    let b = Rect::new(xs[x], ys[y], xs[x + cs], ys[y + rs]);
                    let (inside, rest): (Vec<Char>, Vec<Char>) =
                        chars.drain(..).partition(|c| b.contains(Point::new((c.x0 + c.x1) / 2.0, c.y - c.size * 0.3)));
                    chars = rest;
                    let mut c = if inside.is_empty() { Cell::new(Vec::new()) } else { cell(inside, looks, links) };
                    texts += usize::from(!c.blocks.is_empty());
                    c.colspan = cs as u16;
                    c.rowspan = rs as u16;
                    row.push(c);
                }
                t.rows.push(row);
            }
            if texts < 2 {
                // A frame around a paragraph: put its text back.
                for c in t.rows.into_iter().flatten().filter(|c| !c.blocks.is_empty()) {
                    out.push((area, Table { rows: vec![vec![c]], ..Default::default() }));
                }
                continue;
            }
            t.widths = xs.windows(2).map(|w| (w[1] - w[0]) as f32).collect();
            t.header = bold_row(&t);
            out.push((area, t));
        }
        (out, chars)
    }

    fn bold_row(t: &Table) -> bool {
        let bold = |r: &Vec<Cell>| {
            r.iter().all(|c| match c.blocks.first() {
                Some(Block::Para { inlines, .. }) => inlines.iter().all(|i| matches!(i, Inline::Text { style, text, .. } if style.bold || text.trim().is_empty())),
                _ => true,
            })
        };
        t.rows.len() > 1 && bold(&t.rows[0]) && !bold(&t.rows[1])
    }

    /// Tables without lines: several rows whose pieces line up in three columns or more.
    fn open_tables(segs: &mut Vec<Seg>, looks: &[Look], links: &[(Rect, Arc<str>)]) -> Vec<(Rect, Table)> {
        let mut by_row: Vec<Vec<usize>> = Vec::new();
        for (i, s) in segs.iter().enumerate() {
            match by_row.last_mut().filter(|r| segs[r[0]].row == s.row) {
                Some(r) => r.push(i),
                None => by_row.push(vec![i]),
            }
        }
        let mut out = Vec::new();
        let mut used = vec![false; segs.len()];
        let mut i = 0;
        while i < by_row.len() {
            let k = by_row[i].len();
            if k < 3 {
                i += 1;
                continue;
            }
            let mut spans: Vec<(f64, f64)> = by_row[i].iter().map(|s| (segs[*s].x0, segs[*s].x1)).collect();
            let mut j = i + 1;
            while j < by_row.len() {
                let prev = &segs[by_row[j - 1][0]];
                let cur = &segs[by_row[j][0]];
                if cur.y - prev.y > 3.2 * prev.size || by_row[j].len() > k || by_row[j].len() + 1 < k.max(3) {
                    break;
                }
                // Every piece must fall under exactly one column.
                let place = |s: &Seg| {
                    let hit: Vec<usize> = (0..k).filter(|c| s.x0 < spans[*c].1 + 2.0 && s.x1 > spans[*c].0 - 2.0).collect();
                    if hit.len() == 1 { Some(hit[0]) } else { None }
                };
                let cols: Option<Vec<usize>> = by_row[j].iter().map(|s| place(&segs[*s])).collect();
                let Some(cols) = cols.filter(|c| c.windows(2).all(|w| w[0] < w[1])) else { break };
                for (s, c) in by_row[j].iter().zip(cols) {
                    spans[c].0 = spans[c].0.min(segs[*s].x0);
                    spans[c].1 = spans[c].1.max(segs[*s].x1);
                }
                j += 1;
            }
            let all: Vec<usize> = by_row[i..j].iter().flatten().copied().collect();
            let average = all.iter().map(|s| segs[*s].chars.len()).sum::<usize>() / all.len();
            // Long pieces side by side are columns of text, not a table.
            if j - i >= 3 && average < 28 {
                let mut t = Table { borderless: false, ..Default::default() };
                for r in &by_row[i..j] {
                    let mut row = vec![Cell::new(Vec::new()); k];
                    for s in r {
                        let seg = &segs[*s];
                        let mid = (seg.x0 + seg.x1) / 2.0;
                        let c = (0..k).min_by(|a, b| {
                            let d = |c: &usize| if mid >= spans[*c].0 && mid <= spans[*c].1 { 0.0 } else { (mid - spans[*c].0).abs().min((mid - spans[*c].1).abs()) };
                            d(a).total_cmp(&d(b))
                        });
                        row[c.unwrap()] = cell(seg.chars.clone(), looks, links);
                        used[*s] = true;
                    }
                    t.rows.push(row);
                }
                t.header = bold_row(&t);
                let (top, bottom) = (segs[by_row[i][0]].top(), segs[by_row[j - 1][0]].bottom());
                out.push((Rect::new(spans[0].0, top, spans[k - 1].1, bottom), t));
                i = j;
            } else {
                i += 1;
            }
        }
        let mut n = 0;
        segs.retain(|_| {
            n += 1;
            !used[n - 1]
        });
        out
    }

    /// Reading order: the page is cut along its white bands, columns first.
    fn order(segs: Vec<Seg>, floats: Vec<(Rect, Item)>, out: &mut Vec<Item>) {
        struct Node {
            r: Rect,
            text: bool,
            item: Option<Item>,
            seg: Option<Seg>,
        }
        let mut nodes: Vec<Node> = segs
            .into_iter()
            .map(|s| Node { r: Rect::new(s.x0, s.top(), s.x1.max(s.x0 + 0.1), s.bottom()), text: true, item: None, seg: Some(s) })
            .collect();
        nodes.extend(floats.into_iter().map(|(r, i)| Node { r, text: false, item: Some(i), seg: None }));

        /// The widest vertical band no node crosses, with enough lines on both sides.
        fn gutter(r: &[usize], n: &[Node]) -> Option<f64> {
            let mut iv: Vec<(f64, f64)> = r.iter().map(|i| (n[*i].r.x0, n[*i].r.x1)).collect();
            iv.sort_by(|a, b| a.0.total_cmp(&b.0));
            let mut end = iv.first()?.1;
            let mut best: Option<(f64, f64)> = None;
            for (a, b) in iv {
                if a - end > 6.0 && best.is_none_or(|g| a - end > g.0) {
                    let cut = (a + end) / 2.0;
                    let left = r.iter().filter(|i| n[**i].r.x1 <= cut).count();
                    let lines = |side: bool| r.iter().filter(|i| n[**i].text && (n[**i].r.x1 <= cut) == side).count();
                    let wide = |side: bool| r.iter().filter(|i| (n[**i].r.x1 <= cut) == side).any(|i| n[*i].r.width() > 60.0);
                    if left > 0 && lines(true) >= 3 && lines(false) >= 3 && wide(true) && wide(false) {
                        best = Some((a - end, cut));
                    }
                }
                end = end.max(b);
            }
            best.map(|b| b.1)
        }

        fn split(mut r: Vec<usize>, n: &[Node], out: &mut Vec<(usize, (f64, f64))>, depth: usize) {
            if r.is_empty() {
                return;
            }
            if depth < 40 && r.len() > 5 {
                if let Some(x) = gutter(&r, n) {
                    let (a, b): (Vec<_>, Vec<_>) = r.iter().partition(|i| n[**i].r.x1 <= x);
                    // The right column comes first when the text runs from right to left.
                    let s: String = r.iter().filter_map(|i| n[*i].seg.as_ref()).take(30).map(|s| s.text()).collect();
                    let (a, b) = if mostly_rtl(&s) { (b, a) } else { (a, b) };
                    split(a, n, out, depth + 1);
                    split(b, n, out, depth + 1);
                    return;
                }
                // A title across the columns hides the gutter: cut where it frees the tallest one.
                r.sort_by(|a, b| n[*a].r.y0.total_cmp(&n[*b].r.y0));
                let mut end = n[r[0]].r.y1;
                let mut best: Option<(usize, usize)> = None;
                for k in 1..r.len() {
                    let y = n[r[k]].r.y0;
                    if y > end - 0.5 {
                        for part in [&r[..k], &r[k..]] {
                            if part.len() > 5 && best.is_none_or(|b| part.len() > b.1) && gutter(part, n).is_some() {
                                best = Some((k, part.len()));
                            }
                        }
                    }
                    end = end.max(n[r[k]].r.y1);
                }
                if let Some((k, _)) = best {
                    let b = r.split_off(k);
                    split(r, n, out, depth + 1);
                    split(b, n, out, depth + 1);
                    return;
                }
            }
            // Pieces of one row share the height of the highest one, then go from left to right.
            let mut tops: HashMap<usize, f64> = HashMap::new();
            for s in r.iter().filter_map(|i| n[*i].seg.as_ref()) {
                let t = tops.entry(s.row).or_insert(f64::MAX);
                *t = t.min(s.top());
            }
            let top = |i: usize| n[i].seg.as_ref().map_or(n[i].r.y0, |s| tops[&s.row]);
            r.sort_by(|a, b| top(*a).total_cmp(&top(*b)).then(n[*a].r.x0.total_cmp(&n[*b].r.x0)));
            let texts = || r.iter().filter(|i| n[**i].text).map(|i| n[*i].r);
            let col = (texts().map(|r| r.x0).fold(f64::MAX, f64::min), texts().map(|r| r.x1).fold(f64::MIN, f64::max));
            out.extend(r.iter().map(|i| (*i, col)));
        }

        let mut seq = Vec::new();
        split((0..nodes.len()).collect(), &nodes, &mut seq, 0);
        for (i, col) in seq {
            if let Some(item) = nodes[i].item.take() {
                out.push(item);
            } else if let Some(seg) = nodes[i].seg.take() {
                // Pieces of the same row that stayed together are one line.
                if let Some(Item::Line { seg: l, .. }) = out.last_mut()
                    && l.row == seg.row
                    && seg.x0 >= l.x1
                    && (seg.y - l.y).abs() < 1.0
                {
                    let mut c = std::mem::take(&mut l.chars);
                    if let (Some(a), Some(b)) = (c.last().cloned(), seg.chars.first()) {
                        c.push(space(&a, b));
                    }
                    c.extend(seg.chars);
                    *l = Seg::new(c, seg.row);
                    continue;
                }
                out.push(Item::Line { seg, col });
            }
        }
    }

    struct Cur {
        inlines: Vec<Inline>,
        last: Seg,
        first_x: f64,
        col: (f64, f64),
        kind: What,
        leading: Option<f64>,
        lines: usize,
    }

    #[derive(Clone, PartialEq)]
    enum What {
        Text,
        Heading(u8),
        Bullet(f64),
        Number(f64, u64),
        Code,
    }

    struct Builder<'a> {
        doc: &'a mut Document,
        heads: Vec<i64>,
        body: f64,
        cur: Option<Cur>,
        lists: ListBuilder,
    }

    /// Splits a list mark from the text of its item.
    fn mark(s: &str) -> Option<(Option<u64>, usize)> {
        let t = s.trim_start();
        let first = t.chars().next()?;
        if matches!(first, '•' | '◦' | '▪' | '‣' | '●' | '○' | '■' | '–' | '·' | '\u{f0b7}' | '-' | '*') {
            let rest = &t[first.len_utf8()..];
            let safe = !matches!(first, '-' | '–' | '*' | '·') || rest.starts_with(' ');
            return (safe && !rest.trim().is_empty()).then(|| (None, s.len() - rest.trim_start().len()));
        }
        let d = t.chars().take_while(char::is_ascii_digit).count();
        if (1..=3).contains(&d) {
            let rest = &t[d..];
            if (rest.starts_with(". ") || rest.starts_with(") ")) && !rest[2..].trim().is_empty() {
                return Some((t[..d].parse().ok(), s.len() - rest[2..].trim_start().len()));
            }
        }
        None
    }

    /// Both margins are equal and wide.
    fn centered(s: &Seg, col: (f64, f64)) -> bool {
        let width = col.1 - col.0;
        let (l, r) = (s.x0 - col.0, col.1 - s.x1);
        l > 0.08 * width && (l - r).abs() < 0.04 * width
    }

    impl Builder<'_> {
        fn page(&mut self, items: Vec<Item>, looks: &[Look], links: &[(Rect, Arc<str>)]) {
            for item in items {
                match item {
                    Item::Table(t) => {
                        self.flush();
                        self.lists.reset();
                        if t.columns() == 1 && t.rows.len() == 1 {
                            let c = t.rows.into_iter().next().and_then(|r| r.into_iter().next());
                            self.doc.blocks.extend(c.map(|c| c.blocks).unwrap_or_default());
                        } else {
                            // A table that goes on over the page break.
                            if let Some(Block::Table(p)) = self.doc.blocks.last_mut()
                                && p.columns() == t.columns()
                                && p.widths.len() == t.widths.len()
                                && p.widths.iter().zip(&t.widths).all(|(a, b)| (a - b).abs() < 3.0)
                                && !p.widths.is_empty()
                            {
                                let skip = usize::from(t.header && p.header);
                                p.rows.extend(t.rows.into_iter().skip(skip));
                            } else {
                                self.doc.blocks.push(Block::Table(t));
                            }
                        }
                    }
                    Item::Pic(r, id) => {
                        self.flush();
                        self.doc.blocks.push(Block::Image(ImageRef {
                            id,
                            width: Some(r.width() as f32),
                            height: Some(r.height() as f32),
                            alt: String::new(),
                        }));
                    }
                    Item::Line { seg, col } => self.line(seg, col, looks, links),
                }
            }
        }

        fn heading(&self, seg: &Seg, looks: &[Look]) -> Option<u8> {
            let t = seg.text();
            if !t.chars().any(char::is_alphabetic) {
                return None;
            }
            let k = (seg.size * 2.0).round() as i64;
            if seg.size > self.body * 1.12 && t.chars().count() < 200 {
                return self.heads.iter().position(|h| (h - k).abs() <= 1).map(|i| (i as u8 + 1).min(5));
            }
            // A short bold line of its own, at the size of the text.
            let bold = seg.chars.iter().filter(|c| c.text != " ").all(|c| looks[c.style as usize].bold);
            let ends = t.trim_end().ends_with(['.', ',', ';', ':']);
            (bold && !ends && t.chars().count() < 90 && seg.size >= self.body * 0.97).then(|| (self.heads.len() as u8 + 1).min(6))
        }

        fn line(&mut self, seg: Seg, col: (f64, f64), looks: &[Look], links: &[(Rect, Arc<str>)]) {
            let text = seg.text();
            let heading = self.heading(&seg, looks);
            let rtl = mostly_rtl(&text);
            let mono = seg.chars.iter().filter(|c| c.text != " ").all(|c| looks[c.style as usize].mono);
            let (start, end) = if rtl { (col.1 - seg.x1, seg.x0 - col.0) } else { (seg.x0 - col.0, col.1 - seg.x1) };
            let found = if heading.is_none() && !mono { mark(&text) } else { None };

            if let Some(c) = &mut self.cur {
                let gap = seg.y - c.last.y;
                let em = c.last.size;
                let same_size = (seg.size - em).abs() < 0.08 * em;
                let new_col = gap <= 0.0;
                let prev_end = if rtl { c.last.x0 - c.col.0 } else { c.col.1 - c.last.x1 };
                let last_text = plain(&c.inlines);
                let stops = last_text.trim_end().ends_with(['.', '!', '?', ':', ';', '؟', '»', '”']);
                let width = (c.col.1 - c.col.0).max(1.0);
                let starts_low = text.trim_start().chars().next().is_some_and(char::is_lowercase);
                let joined = match c.kind {
                    What::Heading(l) => heading == Some(l) && gap > 0.0 && gap < 1.7 * em && same_size && prev_end < 0.45 * width,
                    What::Code => mono && !new_col && gap < 1.9 * em,
                    _ => {
                        let spacing = if new_col {
                            // The paragraph may go on in the next column or page.
                            !stops && (starts_low || prev_end < 0.08 * width)
                        } else {
                            let normal = c.leading.unwrap_or(1.45 * em);
                            gap < (normal * 1.22).max(1.05 * em) && gap < 2.1 * em
                        };
                        let indented = match c.kind {
                            What::Text => c.lines > 1 && start - (c.first_x.min(c.last.x0) - c.col.0).max(0.0) > 1.2 * em && !rtl,
                            _ => false,
                        };
                        let short = prev_end > 0.3 * width && (stops || prev_end > 0.55 * width) && !starts_low;
                        heading.is_none() && !mono && found.is_none() && same_size && spacing && !indented && !short
                    }
                };
                if joined {
                    if c.kind == What::Code {
                        c.inlines.push(Inline::Text { text: "\n".into(), style: Style::default(), link: None });
                    } else if last_text.ends_with('-')
                        && starts_low
                        && last_text.trim_end_matches('-').ends_with(char::is_alphabetic)
                    {
                        // Undo the hyphenation of the printed page.
                        if let Some(Inline::Text { text, .. }) = c.inlines.last_mut() {
                            text.pop();
                        }
                    } else if last_text.ends_with('\u{ad}') {
                        if let Some(Inline::Text { text, .. }) = c.inlines.last_mut() {
                            text.pop();
                        }
                    } else if c.kind == What::Text && centered(&c.last, c.col) && centered(&seg, col) {
                        // Title pages and addresses: each centred line stands on its own.
                        c.inlines.push(Inline::Break);
                    } else {
                        match c.inlines.last_mut() {
                            Some(Inline::Text { text, .. }) if !text.ends_with(' ') => text.push(' '),
                            _ => {}
                        }
                    }
                    if gap > 0.0 {
                        c.leading = Some(c.leading.map_or(gap, |l| l.min(gap)));
                    }
                    let code = c.kind == What::Code;
                    let mut inl = inlines(seg.chars.clone(), seg.size, seg.y, looks, links, heading.is_some());
                    if code {
                        let pad = ((seg.x0 - c.first_x) / (seg.size * 0.6)).round().max(0.0) as usize;
                        inl.insert(0, Inline::text(" ".repeat(pad)));
                    }
                    for i in inl {
                        match i {
                            Inline::Text { text, style, link } => push_text(&mut c.inlines, &text, &style, &link),
                            i => c.inlines.push(i),
                        }
                    }
                    c.last = seg;
                    c.col = col;
                    c.lines += 1;
                    return;
                }
                self.flush();
            }

            let mut inl = inlines(seg.chars.clone(), seg.size, seg.y, looks, links, heading.is_some());
            let kind = if let Some(l) = heading {
                What::Heading(l)
            } else if mono && text.len() > 1 {
                What::Code
            } else if let Some((n, skip)) = found {
                strip(&mut inl, skip);
                match n {
                    Some(n) => What::Number(start, n),
                    None => What::Bullet(start),
                }
            } else {
                What::Text
            };
            let _ = end;
            self.cur = Some(Cur { inlines: inl, first_x: seg.x0, last: seg, col, kind, leading: None, lines: 1 });
        }

        fn flush(&mut self) {
            let Some(c) = self.cur.take() else { return };
            let mut fmt = ParaFmt::default();
            if centered(&c.last, c.col) {
                fmt.align = Align::Center;
            }
            match c.kind {
                What::Heading(level) => {
                    self.lists.reset();
                    self.doc.blocks.push(Block::Heading { level, inlines: c.inlines, fmt });
                }
                What::Code => {
                    self.lists.reset();
                    let text = plain(&c.inlines);
                    if c.lines == 1 && text.len() < 60 {
                        self.doc.blocks.push(Block::Para { inlines: c.inlines, fmt });
                    } else {
                        self.doc.blocks.push(Block::Code { lang: None, text });
                    }
                }
                What::Text => {
                    self.lists.reset();
                    self.doc.blocks.push(Block::Para { inlines: c.inlines, fmt });
                }
                What::Bullet(x) => self.item(x, None, c.inlines),
                What::Number(x, n) => self.item(x, Some(n), c.inlines),
            }
        }

        fn item(&mut self, x: f64, number: Option<u64>, inlines: Vec<Inline>) {
            self.lists.item(&mut self.doc.blocks, x as f32, number, inlines);
        }
    }

    /// Removes the first `n` bytes of text.
    fn strip(list: &mut Vec<Inline>, mut n: usize) {
        while n > 0 && !list.is_empty() {
            if let Inline::Text { text, .. } = &mut list[0] {
                if text.len() > n {
                    let mut k = n;
                    while !text.is_char_boundary(k) {
                        k += 1;
                    }
                    *text = text[k..].trim_start().to_string();
                    return;
                }
                n -= text.len();
            }
            list.remove(0);
        }
    }
}
