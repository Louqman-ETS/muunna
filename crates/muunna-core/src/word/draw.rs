//! From the laid out pages to the PDF.

use super::fonts::{Fonts, Glyph};
use super::layout::{Op, Page, TextOp};
use super::model::*;
use crate::{Error, Result};
use krilla::Data;
use krilla::action::{Action, LinkAction};
use krilla::annotation::{Annotation, LinkAnnotation, Target};
use krilla::color::rgb;
use krilla::destination::XyzDestination;
use krilla::geom::{Path, PathBuilder, Point, Rect, Size, Transform};
use krilla::image::Image;
use krilla::metadata::Metadata;
use krilla::num::NormalizedF32;
use krilla::outline::{Outline, OutlineNode};
use krilla::page::PageSettings;
use krilla::paint::{Fill, FillRule, LineCap, LineJoin, LinearGradient, RadialGradient, SpreadMethod, Stop, Stroke, StrokeDash};
use krilla::surface::Surface;
use krilla::text::{Font, GlyphId, KrillaGlyph, Tag};
use std::sync::Arc;

struct Pen<'a> {
    doc: &'a Doc,
    fonts: &'a Fonts,
    loaded: Vec<Option<Font>>,
    images: Vec<Option<Option<Image>>>,
    links: Vec<(Rect, String)>,
    headings: Vec<(usize, f32, u8, String)>,
}

fn fail(e: impl std::fmt::Debug) -> Error {
    crate::invalid(format!("PDF: {e:?}"))
}

pub fn pdf(doc: &Doc, pages: Vec<Page>, fonts: &Fonts) -> Result<Vec<u8>> {
    let mut out = krilla::Document::new();
    let mut pen = Pen {
        doc,
        fonts,
        loaded: vec![None; fonts.faces.len()],
        images: vec![None; doc.images.len()],
        links: Vec::new(),
        headings: Vec::new(),
    };
    for (i, p) in pages.iter().enumerate() {
        let set = PageSettings::from_wh(p.w, p.h).ok_or_else(|| fail("page size"))?;
        let mut page = out.start_page_with(set);
        let mut s = page.surface();
        for o in &p.ops {
            pen.op(&mut s, o, i, 0.0, 0.0);
        }
        s.finish();
        for (r, url) in pen.links.drain(..) {
            page.add_annotation(Annotation::new_link(LinkAnnotation::new(r, Target::Action(Action::Link(LinkAction::new(url)))), None));
        }
        page.finish();
    }
    if !pen.headings.is_empty() {
        out.set_outline(outline(&pen.headings));
    }
    let mut m = Metadata::new();
    if let Some(t) = &doc.title {
        m = m.title(t.clone());
    }
    if let Some(a) = &doc.author {
        m = m.authors(vec![a.clone()]);
    }
    if let Some(l) = &doc.lang {
        m = m.language(l.clone());
    }
    out.set_metadata(m.creator("Muunna".into()));
    out.finish().map_err(fail)
}

fn outline(h: &[(usize, f32, u8, String)]) -> Outline {
    fn level(h: &[(usize, f32, u8, String)], at: &mut usize) -> Vec<OutlineNode> {
        let mut out = Vec::new();
        let Some(first) = h.get(*at) else { return out };
        let depth = first.2;
        while let Some((page, y, d, text)) = h.get(*at) {
            if *d < depth {
                break;
            }
            *at += 1;
            let mut n = OutlineNode::new(text.clone(), XyzDestination::new(*page, Point::from_xy(0.0, *y)));
            if h.get(*at).is_some_and(|n| n.2 > *d) {
                for c in level(h, at) {
                    n.push_child(c);
                }
            }
            out.push(n);
        }
        out
    }
    let mut out = Outline::new();
    let mut at = 0;
    while at < h.len() {
        for n in level(h, &mut at) {
            out.push_child(n);
        }
    }
    out
}

fn fill(c: Rgb) -> Option<Fill> {
    Some(Fill { paint: rgb::Color::new(c[0], c[1], c[2]).into(), ..Default::default() })
}

fn stroke(width: f32, c: Rgb, kind: BorderKind) -> Option<Stroke> {
    let (array, cap) = match kind {
        BorderKind::Dotted => (vec![width, width], LineCap::Butt),
        BorderKind::Dashed => (vec![width * 4.0, width * 3.0], LineCap::Butt),
        _ => (Vec::new(), LineCap::Butt),
    };
    Some(Stroke {
        paint: rgb::Color::new(c[0], c[1], c[2]).into(),
        width,
        line_cap: cap,
        dash: (!array.is_empty()).then_some(StrokeDash { array, offset: 0.0 }),
        ..Default::default()
    })
}

fn path(o: &super::model::Outline, x: f32, y: f32) -> Option<Path> {
    let mut b = PathBuilder::new();
    for s in &o.segs {
        match *s {
            Seg::Move(a, c) => b.move_to(x + a, y + c),
            Seg::Line(a, c) => b.line_to(x + a, y + c),
            Seg::Curve(c) => b.cubic_to(x + c[0], y + c[1], x + c[2], y + c[3], x + c[4], y + c[5]),
            Seg::Close => b.close(),
        }
    }
    b.finish()
}

fn rect(x: f32, y: f32, w: f32, h: f32) -> Option<Path> {
    let mut b = PathBuilder::new();
    b.push_rect(Rect::from_xywh(x, y, w, h)?);
    b.finish()
}

fn opacity(a: f32) -> NormalizedF32 {
    NormalizedF32::new(a.clamp(0.0, 1.0)).unwrap_or(NormalizedF32::ONE)
}

fn steps(stops: &[(f32, Rgb, f32)]) -> Vec<Stop> {
    stops.iter().map(|(at, c, a)| Stop { offset: opacity(*at), color: rgb::Color::new(c[0], c[1], c[2]).into(), opacity: opacity(*a) }).collect()
}

fn paint(p: &Paint, x: f32, y: f32, w: f32, h: f32) -> Option<Fill> {
    match p {
        Paint::Flat(c, a) => fill(*c).map(|f| Fill { opacity: opacity(*a), ..f }),
        Paint::Blend(angle, stops) => {
            let t = angle.to_radians();
            let (dx, dy) = (t.cos(), t.sin());
            // The line of the gradient reaches the corners.
            let half = (w * dx.abs() + h * dy.abs()) / 2.0;
            let (cx, cy) = (x + w / 2.0, y + h / 2.0);
            let g = LinearGradient {
                x1: cx - dx * half,
                y1: cy - dy * half,
                x2: cx + dx * half,
                y2: cy + dy * half,
                transform: Transform::identity(),
                spread_method: SpreadMethod::Pad,
                stops: steps(stops),
                anti_alias: false,
            };
            Some(Fill { paint: g.into(), ..Default::default() })
        }
        Paint::Round((cx, cy), stops) => {
            // The last circle reaches the farthest corner.
            let (rx, ry) = (w * cx.max(1.0 - cx), h * cy.max(1.0 - cy));
            let (cx, cy) = (x + w * cx, y + h * cy);
            let g = RadialGradient {
                fx: cx,
                fy: cy,
                fr: 0.0,
                cx,
                cy,
                cr: (rx * rx + ry * ry).sqrt().max(0.01),
                transform: Transform::identity(),
                spread_method: SpreadMethod::Pad,
                stops: steps(stops),
                anti_alias: false,
            };
            Some(Fill { paint: g.into(), ..Default::default() })
        }
    }
}

impl Pen<'_> {
    fn font(&mut self, face: usize) -> Option<Font> {
        if self.loaded[face].is_none() {
            let f = &self.fonts.faces[face].font;
            let data: Arc<dyn AsRef<[u8]> + Send + Sync> = Arc::new(f.font().data().clone());
            let coords: Vec<_> = f.variations().0.iter().map(|(t, v)| (Tag::new(&t.to_bytes()), v.0)).collect();
            self.loaded[face] = Font::new_variable(Data::from(data), f.font().index(), &coords);
        }
        self.loaded[face].clone()
    }

    fn image(&mut self, id: usize) -> Option<Image> {
        if self.images[id].is_none() {
            let p = &self.doc.images[id];
            let data = Data::from(p.data.clone());
            let img = match p.ext {
                "jpg" => Image::from_jpeg(data, false),
                "gif" => Image::from_gif(data, false),
                _ => Image::from_png(data, false),
            };
            self.images[id] = Some(img.ok());
        }
        self.images[id].clone().flatten()
    }

    fn op(&mut self, s: &mut Surface, o: &Op, page: usize, dx: f32, dy: f32) {
        match o {
            Op::Nothing => {}
            Op::Group(ops, x, y) => {
                for o in ops.iter() {
                    self.op(s, o, page, dx + x, dy + y);
                }
            }
            Op::Text(t) => self.text(s, t, dx, dy),
            Op::Turn { ops, x, y, angle } => {
                let (sin, cos) = angle.to_radians().sin_cos();
                s.push_transform(&Transform::from_row(cos, sin, -sin, cos, x + dx, y + dy));
                for o in ops.iter().filter(|o| !matches!(o, Op::Link { .. } | Op::Heading { .. })) {
                    self.op(s, o, page, 0.0, 0.0);
                }
                s.pop();
            }
            Op::Within { ops, x, y, clip, mirror, opacity: o } => {
                s.push_transform(&Transform::from_translate(x + dx, y + dy));
                let seen = clip.as_ref().and_then(|(c, a, b)| path(c, *a, *b));
                if let Some(p) = &seen {
                    s.push_clip_path(p, &FillRule::NonZero);
                }
                let side = |m: bool| if m { -1.0 } else { 1.0 };
                s.push_transform(&Transform::from_row(side(mirror.0), 0.0, 0.0, side(mirror.1), 0.0, 0.0));
                s.push_opacity(opacity(*o));
                for o in ops.iter().filter(|o| !matches!(o, Op::Link { .. } | Op::Heading { .. })) {
                    self.op(s, o, page, 0.0, 0.0);
                }
                for _ in 0..3 + usize::from(seen.is_some()) {
                    s.pop();
                }
            }
            Op::Rect { x, y, w, h, color } => {
                if let Some(p) = rect(x + dx, y + dy, *w, *h) {
                    s.set_fill(fill(*color));
                    s.set_stroke(None);
                    s.draw_path(&p);
                }
            }
            Op::Line { a, b, width, color, kind } => {
                let (a, b) = ((a.0 + dx, a.1 + dy), (b.0 + dx, b.1 + dy));
                let mut line = |off: f32, width: f32| {
                    let flat = (a.1 - b.1).abs() < (a.0 - b.0).abs();
                    let (ox, oy) = if flat { (0.0, off) } else { (off, 0.0) };
                    let mut p = PathBuilder::new();
                    p.move_to(a.0 + ox, a.1 + oy);
                    p.line_to(b.0 + ox, b.1 + oy);
                    s.set_fill(None);
                    s.set_stroke(stroke(width, *color, *kind));
                    if let Some(p) = p.finish() {
                        s.draw_path(&p);
                    }
                };
                if *kind == BorderKind::Double {
                    line(-width, *width * 0.8);
                    line(*width, *width * 0.8);
                } else {
                    line(0.0, *width);
                }
            }
            Op::Shape { outline, x, y, w, h, fill: f, line, heads } => {
                let (x, y) = (x + dx, y + dy);
                let Some(p) = path(outline.as_ref(), x, y) else { return };
                s.set_fill(f.as_ref().and_then(|f| paint(f, x, y, *w, *h)));
                s.set_stroke(line.and_then(|l| stroke(l.width, l.color, l.kind)));
                s.draw_path(&p);
                for (_, first) in [(heads.0, true), (heads.1, false)].iter().filter(|h| h.0) {
                    let (Some(l), Some((end, from))) = (line, outline.end(*first)) else { continue };
                    let (vx, vy) = (end.0 - from.0, end.1 - from.1);
                    let len = (vx * vx + vy * vy).sqrt();
                    let (vx, vy) = (vx / len, vy / len);
                    let k = l.width.max(1.0) * 3.0;
                    let mut b = PathBuilder::new();
                    b.move_to(x + end.0, y + end.1);
                    b.line_to(x + end.0 - vx * k - vy * k / 2.0, y + end.1 - vy * k + vx * k / 2.0);
                    b.line_to(x + end.0 - vx * k + vy * k / 2.0, y + end.1 - vy * k - vx * k / 2.0);
                    b.close();
                    s.set_fill(fill(l.color));
                    s.set_stroke(None);
                    if let Some(p) = b.finish() {
                        s.draw_path(&p);
                    }
                }
            }
            Op::Trace { outline, x, y, w, h, pen } => {
                let (x, y) = (x + dx, y + dy);
                let Some(p) = path(outline.as_ref(), x, y) else { return };
                let Some(f) = paint(&pen.paint, x, y, *w, *h) else { return };
                s.set_fill(None);
                s.set_stroke(Some(Stroke {
                    paint: f.paint,
                    opacity: f.opacity,
                    width: pen.width,
                    miter_limit: 8.0,
                    line_cap: match pen.cap {
                        Cap::Flat => LineCap::Butt,
                        Cap::Round => LineCap::Round,
                        Cap::Square => LineCap::Square,
                    },
                    line_join: match pen.join {
                        Join::Round => LineJoin::Round,
                        Join::Bevel => LineJoin::Bevel,
                        Join::Miter => LineJoin::Miter,
                    },
                    dash: (!pen.dash.is_empty()).then(|| StrokeDash { array: pen.dash.clone(), offset: 0.0 }),
                }));
                s.draw_path(&p);
            }
            Op::Image { id, x, y, w, h, crop } => {
                let Some(img) = self.image(*id) else { return };
                let (kw, kh) = (1.0 - crop[1] - crop[3], 1.0 - crop[0] - crop[2]);
                if kw <= 0.01 || kh <= 0.01 {
                    return;
                }
                let (fw, fh) = (w / kw, h / kh);
                let Some(size) = Size::from_wh(fw, fh) else { return };
                let cropped = crop.iter().any(|c| c.abs() > 0.0005);
                if cropped {
                    let Some(p) = rect(x + dx, y + dy, *w, *h) else { return };
                    s.push_clip_path(&p, &FillRule::NonZero);
                }
                s.push_transform(&Transform::from_translate(x + dx - crop[3] * fw, y + dy - crop[0] * fh));
                s.draw_image(img, size);
                s.pop();
                if cropped {
                    s.pop();
                }
            }
            Op::Link { x, y, w, h, url } => {
                let ok = ["http://", "https://", "mailto:", "tel:", "ftp://"].iter().any(|p| url.to_ascii_lowercase().starts_with(p));
                if ok && let Some(r) = Rect::from_xywh(x + dx, y + dy, *w, *h) {
                    self.links.push((r, url.to_string()));
                }
            }
            Op::Heading { y, level, text } => self.headings.push((page, y + dy, *level, text.clone())),
        }
    }

    fn text(&mut self, s: &mut Surface, t: &TextOp, dx: f32, dy: f32) {
        if t.opacity <= 0.0 {
            return;
        }
        let Some(font) = self.font(t.face) else { return };
        let f = &self.fonts.faces[t.face];
        let glyphs: Vec<KrillaGlyph> = t.glyphs.iter().map(|g: &Glyph| KrillaGlyph::new(GlyphId::new(g.id as u32), g.adv, g.dx, g.dy, 0.0, g.from as usize..g.to as usize, None)).collect();
        let faded = opacity(t.opacity);
        s.set_fill(fill(t.color).map(|c| Fill { opacity: faded, ..c }));
        s.set_stroke(if f.embolden { stroke(t.size / 32.0, t.color, BorderKind::Single).map(|c| Stroke { opacity: faded, ..c }) } else { None });
        let (x, y) = (t.x + dx, t.y + dy);
        if f.slant || (t.scale - 1.0).abs() > 0.001 {
            s.push_transform(&Transform::from_row(t.scale, 0.0, if f.slant { -0.21 } else { 0.0 }, 1.0, x, y));
            s.draw_glyphs(Point::from_xy(0.0, 0.0), &glyphs, font, &t.text, t.size, false);
            s.pop();
        } else {
            s.draw_glyphs(Point::from_xy(x, y), &glyphs, font, &t.text, t.size, false);
        }
    }
}
