//! Puts what a slide holds at its place.

use super::lines::{self, Edge};
use super::shapes::{self, Piece};
use super::theme::Fill;
use crate::word::fonts::Fonts;
use crate::word::layout::{Engine, Flow, Op, Page, Strip, moved};
use crate::word::model::{BorderKind, Doc, Item, Line, Paint, RunFmt, VAlign};
use std::cell::OnceCell;
use std::rc::Rc;

pub struct Sheet {
    pub w: f32,
    pub h: f32,
    pub parts: Vec<Part>,
}

/// One thing on a slide, before its turn around its middle.
pub struct Part {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    pub turn: f32,
    pub what: What,
    pub text: Option<Text>,
}

pub enum What {
    Nothing,
    Shape { form: Vec<Piece>, fill: Option<Paint>, line: Option<Edge> },
    Picture { id: usize, fill: Fill, form: Vec<Piece>, mirror: (bool, bool), line: Option<Edge> },
    /// The background of the slide, seen through a shape.
    Through { back: Box<What>, form: Vec<Piece>, line: Option<Edge> },
    /// Widths of the columns, then the height and the cells of each row.
    Table(Vec<f32>, Vec<(f32, Vec<Cell>)>),
}

pub struct Cell {
    pub column: usize,
    pub span: (usize, usize),
    pub text: Option<Text>,
}

pub struct Text {
    pub items: Vec<Item>,
    /// Top, right, bottom, left.
    pub inset: [f32; 4],
    pub valign: VAlign,
    /// Degrees that the text turns inside its shape.
    pub turned: f32,
    /// Degrees that it turns once laid out, in the middle of its box.
    pub spin: f32,
    /// How many columns, and the room between them.
    pub columns: (usize, f32),
    /// Text that PowerPoint makes smaller until it stands in its box: how much it already did, and the next steps.
    pub fit: Option<((f32, f32), [OnceCell<Vec<Item>>; STEPS.len()])>,
}

/// The steps of PowerPoint: part of the size, and what the lines lose.
const STEPS: [(f32, f32); 12] = [
    (1.0, 0.1),
    (0.925, 0.1),
    (0.925, 0.2),
    (0.85, 0.2),
    (0.775, 0.2),
    (0.7, 0.2),
    (0.625, 0.2),
    (0.55, 0.2),
    (0.475, 0.2),
    (0.4, 0.2),
    (0.325, 0.2),
    (0.25, 0.2),
];

/// The same paragraphs in a smaller size and with closer lines.
fn smaller(items: &[Item], size: f32, lines: f32) -> Vec<Item> {
    let run = |f: &Rc<RunFmt>| {
        let size = (f.size * size).round().max(1.0);
        Rc::new(RunFmt { size, cs_size: size, ..(**f).clone() })
    };
    let mut out = items.to_vec();
    for i in &mut out {
        let Item::Para(p) = i else { continue };
        p.mark = run(&p.mark);
        p.runs.iter_mut().for_each(|r| r.fmt = run(&r.fmt));
        if let Some(l) = &mut p.label {
            let was = l.fmt.size;
            l.fmt = Rc::new(RunFmt { size: was * size, cs_size: was * size, ..(*l.fmt).clone() });
        }
        p.fmt.before *= size;
        p.fmt.after *= size;
        if let Line::Slide(k) = &mut p.fmt.line {
            *k = (*k - lines).max(0.1);
        }
    }
    out
}

pub fn run(doc: &Doc, sheets: &[Sheet]) -> (Vec<Page>, Fonts) {
    let mut eng = Engine::new(doc);
    let pages = sheets
        .iter()
        .map(|s| {
            let mut ops = Vec::new();
            for p in &s.parts {
                part(&mut eng, p, (s.w, s.h), &mut ops);
            }
            Page { w: s.w, h: s.h, ops }
        })
        .collect();
    (pages, eng.fonts)
}

fn part<'d>(eng: &mut Engine<'d>, p: &'d Part, slide: (f32, f32), out: &mut Vec<Op>) {
    let turned = p.turn.abs() > 0.05;
    let (x, y) = if turned { (-p.w / 2.0, -p.h / 2.0) } else { (p.x, p.y) };
    let mut own = Vec::new();
    match &p.what {
        What::Table(cols, rows) => table(eng, cols, rows, x, y, &mut own),
        What::Through { back, form, line } => {
            let mut all = Vec::new();
            drawing(eng.doc, back, [0.0, 0.0, slide.0, slide.1], &mut all);
            let middle = (p.x + p.w / 2.0, p.y + p.h / 2.0);
            let mut ops = vec![Op::Group(Rc::new(all), -middle.0, -middle.1)];
            if turned {
                // The shape turns, and not what stands behind it.
                ops = vec![Op::Turn { ops: Rc::new(ops), x: 0.0, y: 0.0, angle: -p.turn }];
            }
            let clip = Some((Rc::new(shapes::whole(form)), -p.w / 2.0, -p.h / 2.0));
            own.push(Op::Within { ops: Rc::new(ops), x: x + p.w / 2.0, y: y + p.h / 2.0, clip, mirror: (false, false), opacity: 1.0 });
            edges(form, line.as_ref(), [x, y, p.w, p.h], &mut own);
        }
        what => drawing(eng.doc, what, [x, y, p.w, p.h], &mut own),
    }
    if let Some(t) = &p.text {
        text(eng, t, x, y, p.w, p.h, &mut own);
    }
    if turned && !own.is_empty() {
        out.push(Op::Turn { ops: Rc::new(own), x: p.x + p.w / 2.0, y: p.y + p.h / 2.0, angle: p.turn });
    } else {
        out.extend(own);
    }
}

/// A shape or a picture in its box: left, top, width and height.
fn drawing(doc: &Doc, what: &What, [x, y, w, h]: [f32; 4], out: &mut Vec<Op>) {
    match what {
        What::Shape { form, fill, line } => {
            for p in form {
                if let Some((fill, by)) = fill.as_ref().zip(p.fill) {
                    let fill = if by == 0.0 { fill.clone() } else { shapes::shaded(fill, by) };
                    out.push(Op::Shape { outline: p.outline.clone(), x, y, w, h, fill: Some(Rc::new(fill)), line: None, heads: (false, false) });
                }
                edges(std::slice::from_ref(p), line.as_ref(), [x, y, w, h], out);
            }
        }
        What::Picture { id, fill, form, mirror, line } => {
            let plain = matches!(form.as_slice(), [p] if p.outline.rect) && fill.tile.is_none() && fill.opacity >= 0.999 && *mirror == (false, false);
            let pictures = |x: f32, y: f32| match fill.tile {
                Some(t) => tiles(doc, *id, t, x, y, w, h),
                None => vec![Op::Image { id: *id, x, y, w, h, crop: fill.crop }],
            };
            if plain {
                out.extend(pictures(x, y));
            } else {
                let (cx, cy) = (w / 2.0, h / 2.0);
                out.push(Op::Within { ops: Rc::new(pictures(-cx, -cy)), x: x + cx, y: y + cy, clip: Some((Rc::new(shapes::whole(form)), -cx, -cy)), mirror: *mirror, opacity: fill.opacity });
            }
            edges(form, line.as_ref(), [x, y, w, h], out);
        }
        _ => {}
    }
}

/// The line of a shape, around the pieces that have one.
fn edges(form: &[Piece], line: Option<&Edge>, at: [f32; 4], out: &mut Vec<Op>) {
    if let Some(l) = line {
        form.iter().filter(|p| p.line).for_each(|p| lines::trace(&p.outline, l, at, out));
    }
}

/// The height down to the last line that draws something: empty ones at the end may stand out of the box.
fn seen(s: &Strip) -> f32 {
    let mut before = 0;
    let mut low = 0.0;
    for c in &s.cuts {
        if c.ops > before {
            low = c.y1;
        }
        before = c.ops;
    }
    low
}

/// A picture repeated over a rectangle.
fn tiles(doc: &Doc, id: usize, [sx, sy, tx, ty]: [f32; 4], x: f32, y: f32, w: f32, h: f32) -> Vec<Op> {
    let (pw, ph) = doc.images[id].points();
    let (pw, ph) = (pw * sx.abs(), ph * sy.abs());
    let crop = [0.0; 4];
    // Too many to be seen one by one.
    if !(pw > 0.5 && ph > 0.5) || (w / pw) * (h / ph) > 4000.0 {
        return vec![Op::Image { id, x, y, w, h, crop }];
    }
    let mut out = Vec::new();
    let mut v = ty.rem_euclid(ph) - ph;
    while v < h {
        let mut u = tx.rem_euclid(pw) - pw;
        while u < w {
            if u + pw > 0.0 && v + ph > 0.0 {
                out.push(Op::Image { id, x: x + u, y: y + v, w: pw, h: ph, crop });
            }
            u += pw;
        }
        v += ph;
    }
    out
}

fn text<'d>(eng: &mut Engine<'d>, t: &'d Text, x: f32, y: f32, w: f32, h: f32, out: &mut Vec<Op>) {
    if t.turned == 0.0 && t.spin == 0.0 {
        return straight(eng, t, t.inset, x, y, w, h, out);
    }
    let i = t.inset;
    let mut own = Vec::new();
    match t.turned as i32 {
        90 => straight(eng, t, [i[1], i[2], i[3], i[0]], -h / 2.0, -w / 2.0, h, w, &mut own),
        270 => straight(eng, t, [i[3], i[0], i[1], i[2]], -h / 2.0, -w / 2.0, h, w, &mut own),
        _ => straight(eng, t, i, -w / 2.0, -h / 2.0, w, h, &mut own),
    }
    out.push(Op::Turn { ops: Rc::new(own), x: x + w / 2.0, y: y + h / 2.0, angle: t.turned + t.spin });
}

#[allow(clippy::too_many_arguments)]
fn straight<'d>(eng: &mut Engine<'d>, t: &'d Text, i: [f32; 4], x: f32, y: f32, w: f32, h: f32, out: &mut Vec<Op>) {
    let (n, gap) = t.columns;
    let wide = ((w - i[1] - i[3] - gap * (n as f32 - 1.0)) / n as f32).max(1.0);
    let mut strip = Flow::strip(eng, &t.items, wide, None);
    let room = h - i[0] - i[2];
    // A line or so too many comes from a font that is missing here: the sizes of the file are better.
    if let Some((done, next)) = t.fit.as_ref().filter(|_| seen(&strip) > room * n as f32 * 1.12 + 1.0) {
        let steps = STEPS.iter().zip(next).filter(|(s, _)| s.0 < done.0 - 0.001 || s.0 < done.0 + 0.001 && s.1 > done.1 + 0.001);
        for (s, items) in steps {
            if seen(&strip) <= room * n as f32 + 1.0 || room < 1.0 {
                break;
            }
            strip = Flow::strip(eng, items.get_or_init(|| smaller(&t.items, s.0 / done.0, (s.1 - done.1).max(0.0))), wide, None);
        }
    }
    if n > 1 && strip.h > room {
        // Lines go down the first column, then down the next.
        let (mut column, mut top) = (0, 0.0);
        for (k, c) in strip.cuts.iter().enumerate() {
            if c.y1 - top > room + 0.5 && column + 1 < n && c.y0 > top {
                column += 1;
                top = c.y0;
            }
            let from = if k == 0 { 0 } else { strip.cuts[k - 1].ops };
            out.extend(strip.ops[from..c.ops].iter().map(|o| moved(o, x + i[3] + column as f32 * (wide + gap), y + i[0] - top)));
        }
        return;
    }
    let dy = match t.valign {
        VAlign::Top => 0.0,
        VAlign::Center => (room - strip.h) / 2.0,
        VAlign::Bottom => room - strip.h,
    };
    out.extend(strip.ops.iter().map(|o| moved(o, x + i[3], y + i[0] + dy)));
}

/// The text of a table in its cells, between thin lines.
fn table<'d>(eng: &mut Engine<'d>, cols: &[f32], rows: &'d [(f32, Vec<Cell>)], x: f32, y: f32, out: &mut Vec<Op>) {
    let mut left = vec![0.0];
    for c in cols {
        left.push(left[left.len() - 1] + c);
    }
    let width = |c: &Cell| left[(c.column + c.span.0).min(cols.len())] - left[c.column];
    let mut heights: Vec<f32> = rows.iter().map(|r| r.0).collect();
    for (h, r) in heights.iter_mut().zip(rows) {
        // A row grows with its text.
        for c in r.1.iter().filter(|c| c.span.1 == 1) {
            if let Some(t) = c.text.as_ref().filter(|t| t.turned == 0.0) {
                let s = Flow::strip(eng, &t.items, (width(c) - t.inset[1] - t.inset[3]).max(1.0), None);
                *h = h.max(s.h + t.inset[0] + t.inset[2]);
            }
        }
    }
    let mut top = y;
    for (i, r) in rows.iter().enumerate() {
        for c in &r.1 {
            let (cx, w) = (x + left[c.column], width(c));
            let h: f32 = heights[i..(i + c.span.1).min(rows.len())].iter().sum();
            let mut edge = |a: (f32, f32), b: (f32, f32)| out.push(Op::Line { a, b, width: 0.5, color: [160; 3], kind: BorderKind::Single });
            if i == 0 {
                edge((cx, top), (cx + w, top));
            }
            if c.column == 0 {
                edge((cx, top), (cx, top + h));
            }
            edge((cx, top + h), (cx + w, top + h));
            edge((cx + w, top), (cx + w, top + h));
            if let Some(t) = &c.text {
                text(eng, t, cx, top, w, h, out);
            }
        }
        top += heights[i];
    }
}
