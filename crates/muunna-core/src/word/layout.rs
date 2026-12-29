//! Line and page breaking after the rules of Word.

use super::fonts::{Fonts, Glyph, Shaped};
use super::model::*;
use super::number;
use crate::Result;
use std::collections::HashMap;
use std::rc::Rc;

/// Something to draw, in points from the top left corner of the page.
#[derive(Clone)]
pub enum Op {
    /// Held for the background of a paragraph.
    Nothing,
    Text(TextOp),
    Rect { x: f32, y: f32, w: f32, h: f32, color: Rgb },
    Line { a: (f32, f32), b: (f32, f32), width: f32, color: Rgb, kind: BorderKind },
    Image { id: usize, x: f32, y: f32, w: f32, h: f32, crop: [f32; 4] },
    Shape { outline: Rc<Outline>, x: f32, y: f32, w: f32, h: f32, fill: Option<Rc<Paint>>, line: Option<Border>, heads: (bool, bool) },
    /// The line of an outline, drawn with a pen of its own.
    Trace { outline: Rc<Outline>, x: f32, y: f32, w: f32, h: f32, pen: Rc<Pencil> },
    /// The same around a point, turned by some degrees.
    Turn { ops: Rc<Vec<Op>>, x: f32, y: f32, angle: f32 },
    /// The same around a point, seen through an outline placed from there, mirrored or faded.
    Within { ops: Rc<Vec<Op>>, x: f32, y: f32, clip: Option<(Rc<Outline>, f32, f32)>, mirror: (bool, bool), opacity: f32 },
    Link { x: f32, y: f32, w: f32, h: f32, url: Rc<str> },
    Heading { y: f32, level: u8, text: String },
    /// A group of operations with its own place.
    Group(Rc<Vec<Op>>, f32, f32),
}

#[derive(Clone)]
pub struct TextOp {
    pub x: f32,
    pub y: f32,
    pub face: usize,
    pub size: f32,
    /// Horizontal scale.
    pub scale: f32,
    pub color: Rgb,
    pub opacity: f32,
    pub text: String,
    pub glyphs: Vec<Glyph>,
}

pub struct Page {
    pub w: f32,
    pub h: f32,
    pub ops: Vec<Op>,
}

#[derive(Clone)]
enum P<'d> {
    Text(Rc<Shaped>),
    Space(Rc<Shaped>),
    Tab,
    MarginTab(Align),
    Line,
    Page,
    Column,
    Shape(&'d Shape),
    Float(&'d Float),
    Note(Rc<str>),
    Hint,
}

#[derive(Clone)]
struct Piece<'d> {
    kind: P<'d>,
    w: f32,
    fmt: Rc<RunFmt>,
    link: Option<Rc<str>>,
    face: usize,
    size: f32,
    raise: f32,
    level: u8,
    /// The line may end after it.
    brk: bool,
}

pub struct Prepared<'d> {
    pieces: Vec<Piece<'d>>,
    /// Height of the paragraph mark: above and under the base line.
    mark: (f32, f32),
    label_shift: f32,
    floats: bool,
    bidi: bool,
    dynamic: bool,
}

struct Placed {
    end: (usize, usize),
    /// Piece, its shape when it was cut, and its width.
    parts: Vec<(usize, Option<Rc<Shaped>>, f32)>,
    w: f32,
    forced: Option<u8>,
    /// Whether anything visible stands on the line.
    solid: bool,
    limit: f32,
}

#[derive(Clone, Copy)]
pub struct Cut {
    pub y0: f32,
    pub y1: f32,
    pub ops: usize,
}

#[derive(Clone, Copy, Debug)]
struct Zone {
    x0: f32,
    y0: f32,
    x1: f32,
    y1: f32,
    full: bool,
}

/// Content laid out on an endless strip: a cell, a header, a note.
#[derive(Default)]
pub struct Strip {
    pub ops: Vec<Op>,
    pub cuts: Vec<Cut>,
    pub h: f32,
    /// Right edge of the widest line.
    pub w: f32,
    /// Width of the widest line with its indent.
    pub natural: f32,
    /// Notes called from here.
    pub notes: Vec<Rc<str>>,
}

#[derive(Default)]
struct PageBuild {
    w: f32,
    h: f32,
    sect: usize,
    number: u32,
    first: bool,
    behind: Vec<Op>,
    ops: Vec<Op>,
    cuts: Vec<Cut>,
    zones: Vec<Zone>,
    top: f32,
    bottom: f32,
    notes: Vec<Rc<str>>,
    note_h: f32,
}

#[derive(Clone, Copy)]
pub struct State {
    page: usize,
    ops: usize,
    behind: usize,
    cuts: usize,
    zones: usize,
    notes: usize,
    note_h: f32,
    col: usize,
    pub y: f32,
    top: f32,
    low: f32,
    /// At the top of a page or column reached without an explicit break.
    pub auto_top: bool,
    pub at_top: bool,
}

impl State {
    /// On the same page and in the same column.
    pub fn same_place(&self, o: &State) -> bool {
        self.page == o.page && self.col == o.col
    }
}

/// What is shared by the text, the headers, the cells...
pub struct Engine<'d> {
    pub doc: &'d Doc,
    pub fonts: Fonts,
    prepared: HashMap<*const Para, Rc<Prepared<'d>>>,
    heights: HashMap<(*const Para, u32), Rc<Vec<f32>>>,
    page: u32,
    page_format: String,
    count: u32,
    uses_count: bool,
    notes: HashMap<Rc<str>, Rc<Strip>>,
    endnotes: Vec<Rc<str>>,
    depth: usize,
}

/// Where a strip will stand, for the drawings placed from the page.
#[derive(Clone, Copy)]
pub struct Origin {
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    left: f32,
    right: f32,
    top: f32,
    bottom: f32,
}

pub struct Flow<'e, 'd> {
    pub eng: &'e mut Engine<'d>,
    pages: Vec<PageBuild>,
    pub st: State,
    sect: usize,
    left: f32,
    cols: Vec<(f32, f32)>,
    pub strip: bool,
    origin: Option<Origin>,
    balance: Option<(usize, f32)>,
    wide: f32,
    natural: f32,
    hint: bool,
    /// Inside a text frame: its paragraphs are laid out as usual.
    inside: bool,
    /// Space already left under the last paragraph.
    under: f32,
}

const FAR: f32 = 1.0e7;

pub fn run(doc: &Doc) -> Result<(Vec<Page>, Fonts)> {
    let mut eng = Engine::new(doc);
    let mut pages = Flow::body(&mut eng);
    if eng.uses_count && pages.len() as u32 != eng.count {
        eng.count = pages.len() as u32;
        pages = Flow::body(&mut eng);
    }
    eng.count = pages.len() as u32;
    let mut out = Vec::with_capacity(pages.len());
    for p in pages {
        let mut ops = eng.margins(&p);
        ops.extend(p.behind);
        ops.extend(p.ops);
        out.push(Page { w: p.w, h: p.h, ops });
    }
    Ok((out, eng.fonts))
}

fn close(a: f32, b: f32) -> bool {
    (a - b).abs() < 0.05
}

pub fn moved(op: &Op, dx: f32, dy: f32) -> Op {
    let mut op = op.clone();
    match &mut op {
        Op::Nothing => {}
        Op::Text(t) => {
            t.x += dx;
            t.y += dy;
        }
        Op::Rect { x, y, .. } | Op::Image { x, y, .. } | Op::Shape { x, y, .. } | Op::Trace { x, y, .. } | Op::Turn { x, y, .. } | Op::Within { x, y, .. } | Op::Link { x, y, .. } | Op::Group(_, x, y) => {
            *x += dx;
            *y += dy;
        }
        Op::Line { a, b, .. } => {
            *a = (a.0 + dx, a.1 + dy);
            *b = (b.0 + dx, b.1 + dy);
        }
        Op::Heading { y, .. } => *y += dy,
    }
    op
}

fn wide_char(c: char) -> bool {
    matches!(c, '\u{1100}'..='\u{11ff}' | '\u{2e80}'..='\u{9fff}' | '\u{ac00}'..='\u{d7af}' | '\u{f900}'..='\u{faff}' | '\u{ff00}'..='\u{ffef}' | '\u{20000}'..='\u{3ffff}')
}

fn complex(c: char) -> bool {
    matches!(c, '\u{590}'..='\u{8ff}' | '\u{fb1d}'..='\u{fdff}' | '\u{fe70}'..='\u{feff}')
}

/// Asian signs that may not start a line.
fn sticks(c: char) -> bool {
    "、。，．・：；？！）］｝〉》」』】〕”’ーぁぃぅぇぉっゃゅょァィゥェォッャュョ々".contains(c)
}

impl<'d> Engine<'d> {
    pub fn new(doc: &'d Doc) -> Self {
        Engine {
            doc,
            fonts: Fonts::default(),
            prepared: HashMap::new(),
            heights: HashMap::new(),
            page: 1,
            page_format: "decimal".into(),
            count: 1,
            uses_count: false,
            notes: HashMap::new(),
            endnotes: Vec::new(),
            depth: 0,
        }
    }

    fn prepare(&mut self, p: &'d Para) -> Rc<Prepared<'d>> {
        if let Some(r) = self.prepared.get(&(p as *const Para)) {
            return r.clone();
        }
        let r = Rc::new(self.build(p));
        if !r.dynamic {
            self.prepared.insert(p, r.clone());
        }
        r
    }

    /// Height above and under the base line for a format.
    fn natural(&mut self, f: &RunFmt) -> (f32, f32) {
        let face = self.fonts.face(&f.font, f.bold, f.italic);
        let k = &self.fonts.faces[face];
        (k.up * f.size, k.down * f.size)
    }

    fn build(&mut self, p: &'d Para) -> Prepared<'d> {
        let mut out = Prepared { pieces: Vec::new(), mark: self.natural(&p.mark), label_shift: 0.0, floats: false, bidi: false, dynamic: false };
        let base = u8::from(p.fmt.rtl);
        // The direction of each character, when some go from right to left.
        let mut levels: Option<Vec<u8>> = None;
        if p.fmt.rtl || p.runs.iter().any(|r| matches!(&r.kind, Kind::Text(t) if t.chars().any(complex))) {
            let mut all = String::new();
            for r in &p.runs {
                match &r.kind {
                    Kind::Text(t) => all.push_str(t),
                    _ => all.push('\u{fffc}'),
                }
            }
            let info = unicode_bidi::BidiInfo::new(&all, Some(if p.fmt.rtl { unicode_bidi::Level::rtl() } else { unicode_bidi::Level::ltr() }));
            levels = Some(info.levels.iter().map(|l| l.number()).collect());
            out.bidi = true;
        }
        if let Some(l) = &p.label {
            let from = out.pieces.len();
            self.text(&l.text, &l.fmt, None, &|_| base, &mut out.pieces);
            for x in &mut out.pieces[from..] {
                x.brk = false;
            }
            let w: f32 = out.pieces.iter().map(|x| x.w).sum();
            out.label_shift = match l.align {
                Align::Right => -w,
                Align::Center => -w / 2.0,
                _ => 0.0,
            };
            match l.after {
                After::Tab => self.mark(P::Tab, &l.fmt, base, &mut out.pieces),
                After::Space => self.text("\u{a0}", &l.fmt, None, &|_| base, &mut out.pieces),
                After::Nothing => {}
            }
        }
        let mut at = 0;
        for r in &p.runs {
            let len = if let Kind::Text(t) = &r.kind { t.len() } else { 3 };
            let level = |i: usize| levels.as_ref().map_or(0, |l| l.get(at + i).copied().unwrap_or(base));
            let v = &mut out.pieces;
            match &r.kind {
                Kind::Text(t) => self.text(t, &r.fmt, r.link.as_ref(), &level, v),
                Kind::PageNumber | Kind::PageCount => {
                    out.dynamic = true;
                    let s = if matches!(r.kind, Kind::PageCount) {
                        self.uses_count = true;
                        self.count.to_string()
                    } else {
                        number::format(self.page, &self.page_format)
                    };
                    self.text(&s, &r.fmt, None, &level, v);
                }
                Kind::Tab => self.mark(P::Tab, &r.fmt, base, v),
                Kind::MarginTab(a) => self.mark(P::MarginTab(*a), &r.fmt, base, v),
                Kind::Line => self.mark(P::Line, &r.fmt, base, v),
                Kind::Page => self.mark(P::Page, &r.fmt, base, v),
                Kind::Column => self.mark(P::Column, &r.fmt, base, v),
                Kind::Hint => self.mark(P::Hint, &r.fmt, base, v),
                Kind::Float(f) => {
                    out.floats = true;
                    self.mark(P::Float(f), &r.fmt, base, v);
                }
                Kind::Shape(s) => {
                    if let Some(l) = v.last_mut() {
                        l.brk = true;
                    }
                    self.mark(P::Shape(s), &r.fmt, level(0), v);
                    let l = v.last_mut().unwrap();
                    l.w = s.w;
                    l.brk = true;
                    l.link = r.link.clone();
                }
                Kind::Note(key, mark) => {
                    let label = if mark.is_empty() { self.note_mark(key) } else { mark.clone() };
                    if !mark.is_empty() {
                        self.mark(P::Note(key.clone()), &r.fmt, base, v);
                    }
                    self.text(&label, &r.fmt, None, &level, v);
                }
            }
            at += len;
        }
        out
    }

    fn note_mark(&self, key: &str) -> String {
        fn find(items: &[Item], key: &str) -> Option<String> {
            items.iter().find_map(|i| match i {
                Item::Para(p) => p.runs.iter().find_map(|r| match &r.kind {
                    Kind::Note(k, m) if &**k == key && !m.is_empty() => Some(m.clone()),
                    _ => None,
                }),
                Item::Table(t) => t.rows.iter().flat_map(|r| &r.cells).find_map(|c| find(&c.items, key)),
            })
        }
        self.doc.sections.iter().find_map(|s| find(&s.items, key)).unwrap_or_default()
    }

    fn mark(&mut self, kind: P<'d>, fmt: &Rc<RunFmt>, level: u8, out: &mut Vec<Piece<'d>>) {
        let brk = matches!(kind, P::Tab);
        let face = self.fonts.face(&fmt.font, fmt.bold, fmt.italic);
        out.push(Piece { kind, w: 0.0, fmt: fmt.clone(), link: None, face, size: fmt.size, raise: fmt.raise, level, brk });
    }

    fn text(&mut self, s: &str, fmt: &Rc<RunFmt>, link: Option<&Rc<str>>, level: &dyn Fn(usize) -> u8, out: &mut Vec<Piece<'d>>) {
        let latin = self.fonts.face(&fmt.font, fmt.bold, fmt.italic);
        let (mut size, mut raise) = (fmt.size, fmt.raise);
        if fmt.sup || fmt.sub {
            raise += if fmt.sup { size * 0.33 } else { -size * 0.14 };
            size *= 0.65;
        }
        let kern = fmt.kern.is_some_and(|k| fmt.size >= k);
        let mut push = |fonts: &mut Fonts, text: &str, face: usize, size: f32, level: u8, space: bool, brk: bool| {
            let shaped = fonts.shape(face, text, kern, level % 2 == 1);
            let w = shaped.w * size * fmt.scale + fmt.spacing * shaped.count as f32;
            let kind = if space { P::Space(shaped) } else { P::Text(shaped) };
            out.push(Piece { kind, w, fmt: fmt.clone(), link: link.cloned(), face, size, raise, level, brk });
        };
        let mut from = 0;
        let mut cur: Option<(usize, u8, bool, f32)> = None;
        let mut prev = ' ';
        for (i, c) in s.char_indices() {
            let lv = level(i);
            let space = c == ' ';
            if matches!(c, '\u{ad}' | '\u{200b}' | '\u{feff}') {
                if let Some((f, l, sp, z)) = cur.take() {
                    push(&mut self.fonts, &s[from..i], f, z, l, sp, c == '\u{200b}');
                }
                prev = c;
                continue;
            }
            let (face, z) = if (c as u32) < 0x250 || c.is_whitespace() && !matches!(c, '\u{3000}') {
                (if self.fonts.simple(latin, c).is_some() { latin } else { self.fonts.for_char(latin, c, fmt.bold, fmt.italic) }, size)
            } else if complex(c) {
                let f = self.fonts.face(&fmt.cs_font, fmt.cs_bold, fmt.cs_italic);
                (self.fonts.for_char(f, c, fmt.cs_bold, fmt.cs_italic), size * fmt.cs_size / fmt.size.max(0.1))
            } else if wide_char(c) {
                let f = self.fonts.face(&fmt.ea_font, fmt.bold, fmt.italic);
                (self.fonts.for_char(f, c, fmt.bold, fmt.italic), size)
            } else {
                (self.fonts.for_char(latin, c, fmt.bold, fmt.italic), size)
            };
            let split = match cur {
                Some((f, l, sp, _)) => {
                    let after = wide_char(prev) && !sticks(c) || wide_char(c) && !sticks(c);
                    let hyphen = matches!(prev, '-' | '\u{2010}' | '\u{2013}' | '\u{2014}') && !matches!(c, '-' | '\u{2010}' | '\u{2013}' | '\u{2014}') && !space;
                    (f != face || l != lv || sp != space || after || hyphen).then_some(sp || after || hyphen && i - from > prev.len_utf8())
                }
                None => None,
            };
            if let (Some(brk), Some((f, l, sp, z))) = (split, cur) {
                push(&mut self.fonts, &s[from..i], f, z, l, sp, brk);
                cur = None;
            }
            if cur.is_none() {
                from = i;
                cur = Some((face, lv, space, z));
            }
            prev = c;
        }
        if let Some((f, l, sp, z)) = cur {
            let brk = sp || matches!(prev, '-' | '\u{2013}' | '\u{2014}') && s.len() > 1 || wide_char(prev);
            push(&mut self.fonts, &s[from..], f, z, l, sp, brk);
        }
    }

    /// Lines of a paragraph that has the whole width for itself.
    fn heights(&mut self, p: &'d Para, w: f32) -> Rc<Vec<f32>> {
        let key = (p as *const Para, w.to_bits());
        if let Some(h) = self.heights.get(&key) {
            return h.clone();
        }
        let prep = self.prepare(p);
        let mut out = Vec::new();
        let mut at = (0, 0);
        loop {
            let first = out.is_empty();
            let l = self.line(p, &prep, at, 0.0, w, first);
            let last = ends(&prep, &l);
            let (_, h) = self.line_height(p, &prep, &l);
            out.push(h);
            if last || out.len() > 5000 {
                break;
            }
            at = l.end;
        }
        let out = Rc::new(out);
        self.heights.insert(key, out.clone());
        out
    }

    fn next_tab(&self, f: &ParaFmt, x: f32) -> Tab {
        let hang = (x < f.left - 0.05).then_some(Tab { at: f.left, kind: TabKind::Left, leader: None });
        let own = f.tabs.iter().find(|t| t.kind != TabKind::Bar && t.at > x + 0.05).copied();
        match (own, hang) {
            (Some(a), Some(b)) => return if b.at < a.at { b } else { a },
            (Some(a), None) | (None, Some(a)) => return a,
            _ => {}
        }
        let step = self.doc.tab;
        Tab { at: ((x + 0.05) / step).floor() * step + step, kind: TabKind::Left, leader: None }
    }

    /// Fills a line from `start`, between the two sides `x0` and `x1` counted from the column.
    fn line(&mut self, p: &Para, prep: &Prepared<'d>, start: (usize, usize), x0: f32, x1: f32, first: bool) -> Placed {
        let f = &p.fmt;
        let v = &prep.pieces;
        let mut x = x0 + f.left + if first { f.first + prep.label_shift } else { 0.0 };
        let begin = x;
        let mut limit = (x1 - f.right).max(x + 1.0);
        let shrink = f.align == Align::Justify && self.doc.compat >= 15;
        let mut out = Placed { end: start, parts: Vec::new(), w: 0.0, forced: None, solid: false, limit };
        // The last place where the line may end: parts, width.
        let mut good: Option<(usize, usize)> = None;
        let mut i = start.0;
        let mut cut = start.1;
        let mut spaces = 0.0;
        while let Some(pc) = v.get(i) {
            let mut w = pc.w;
            let mut own = None;
            match &pc.kind {
                P::Text(s) => {
                    if cut > 0 {
                        let part = slice(s, cut, s.glyphs.len());
                        w = part.w * pc.size * pc.fmt.scale + pc.fmt.spacing * part.count as f32;
                        own = Some(Rc::new(part));
                    }
                }
                P::Tab => {
                    let t = self.next_tab(f, x - x0);
                    let stop = t.at + x0;
                    if stop > limit + 0.05 {
                        // Stops beyond the right side still work for text aligned on them.
                        if matches!(t.kind, TabKind::Right | TabKind::Center | TabKind::Decimal) || f.tabs.iter().any(|k| close(k.at, t.at)) {
                            limit = limit.max(stop);
                            {
                                // What follows may stand out too.
                                let word = v[i + 1..].iter().take_while(|n| matches!(n.kind, P::Text(_) | P::Note(_))).map(|n| n.w).sum::<f32>();
                                limit = limit.max(x + word);
                            }
                            if t.kind == TabKind::Left {
                                let after: f32 = v[i + 1..].iter().take_while(|n| !matches!(n.kind, P::Tab | P::MarginTab(_) | P::Line | P::Page | P::Column)).map(|n| n.w).sum();
                                limit = limit.max(stop + after);
                            }
                        } else if v[i + 1..].iter().all(|n| match &n.kind {
                            P::Text(t) => t.text.chars().all(char::is_whitespace),
                            k => matches!(k, P::Space(_) | P::Tab | P::Hint),
                        }) {
                            out.parts.push((i, None, 0.0));
                            i += 1;
                            continue;
                        } else if x > begin + 0.1 && i > start.0 {
                            break;
                        }
                    }
                    w = (stop - x).max(0.0);
                    if t.kind != TabKind::Left {
                        let mut after = 0.0;
                        for n in &v[i + 1..] {
                            match &n.kind {
                                P::Tab | P::MarginTab(_) | P::Line | P::Page | P::Column => break,
                                P::Text(s) if t.kind == TabKind::Decimal => {
                                    if let Some(g) = s.glyphs.iter().position(|g| matches!(s.text.as_bytes().get(g.from as usize), Some(b'.' | b','))) {
                                        after += slice(s, 0, g).w * n.size;
                                        break;
                                    }
                                }
                                _ => {}
                            }
                            after += n.w;
                        }
                        w = (w - if t.kind == TabKind::Center { after / 2.0 } else { after }).max(0.0);
                    }
                }
                P::MarginTab(a) => {
                    let mut after = 0.0;
                    for n in &v[i + 1..] {
                        if matches!(n.kind, P::Tab | P::MarginTab(_) | P::Line | P::Page | P::Column) {
                            break;
                        }
                        after += n.w;
                    }
                    let to = match a {
                        Align::Right => x1 - after,
                        Align::Center => (x0 + x1 - after) / 2.0,
                        _ => x0,
                    };
                    w = (to - x).max(0.0);
                }
                P::Line | P::Page | P::Column => {
                    out.parts.push((i, None, 0.0));
                    out.end = (i + 1, 0);
                    out.forced = Some(match pc.kind {
                        P::Line => 0,
                        P::Page => 1,
                        _ => 2,
                    });

                    i += 1;
                    break;
                }
                _ => {}
            }
            let space = matches!(pc.kind, P::Space(_));
            let room = if shrink { spaces * 0.2 } else { 0.0 };
            if !space && w > 0.0 && x + w > limit + room + 0.05 {
                if let Some((parts, end)) = good {
                    out.parts.truncate(parts);
                    out.end = (end, 0);
                    return self.finish(out, v);
                }
                if let P::Text(s) = &pc.kind {
                    // A word longer than the line is cut where it must be.
                    let s = own.as_ref().unwrap_or(s);
                    let mut sum = 0.0;
                    let mut n = 0;
                    for g in &s.glyphs {
                        sum += g.adv * pc.size * pc.fmt.scale + pc.fmt.spacing;
                        if x + sum > limit + 0.02 && (n > 0 || !out.parts.is_empty()) {
                            break;
                        }
                        n += 1;
                    }
                    if n < s.glyphs.len() {
                        if n > 0 {
                            let part = slice(s, 0, n);
                            let w = part.w * pc.size * pc.fmt.scale + pc.fmt.spacing * part.count as f32;
                            out.parts.push((i, Some(Rc::new(part)), w));
                        }
                        out.end = (i, cut + n);
                        return self.finish(out, v);
                    }
                } else if !out.parts.is_empty() && matches!(pc.kind, P::Shape(_)) {
                    out.end = (i, 0);
                    return self.finish(out, v);
                }
            }
            if space {
                spaces += w;
            } else if matches!(pc.kind, P::Tab) {
                spaces = 0.0;
            }
            x += w;
            out.parts.push((i, own, w));
            cut = 0;
            i += 1;
            if pc.brk {
                good = Some((out.parts.len(), i));
            }
        }
        out.end = out.end.max((i, 0));
        out.limit = limit;
        self.finish(out, v)
    }

    fn finish(&self, mut l: Placed, v: &[Piece]) -> Placed {
        // Spaces at the end of a line hang outside.
        let mut end = l.parts.len();
        while end > 0 && matches!(v[l.parts[end - 1].0].kind, P::Space(_) | P::Line | P::Page | P::Column | P::Hint | P::Float(_)) {
            end -= 1;
        }
        l.w = l.parts[..end].iter().map(|p| p.2).sum();
        l.solid = l.parts.iter().any(|p| !matches!(v[p.0].kind, P::Page | P::Column | P::Hint | P::Float(_) | P::Space(_)));
        l
    }

    /// Distance from the top of the line to the base line, and height of the line.
    fn line_height(&mut self, p: &Para, prep: &Prepared<'d>, l: &Placed) -> (f32, f32) {
        let (mut up, mut down) = (0.0f32, 0.0f32);
        // Only the text counts in a multiple of the line, not the pictures.
        let mut text = (0.0f32, 0.0f32);
        let slide = matches!(p.fmt.line, Line::Slide(_));
        let even = |(up, down): (f32, f32), size: f32| if slide && up + down > 0.0 { (up * 1.2 * size / (up + down), down * 1.2 * size / (up + down)) } else { (up, down) };
        for (i, _, _) in &l.parts {
            let pc = &prep.pieces[*i];
            let (a, d) = match &pc.kind {
                P::Shape(s) => (s.h + pc.raise, 0.0),
                P::Hint | P::Float(_) | P::Note(_) => continue,
                P::Text(_) | P::Space(_) | P::Tab | P::MarginTab(_) | P::Line | P::Page | P::Column => {
                    let k = &self.fonts.faces[pc.face];
                    // Raised signs keep the room of the normal size.
                    let z = if pc.fmt.sup || pc.fmt.sub { pc.fmt.size } else { pc.size };
                    let (a, d) = even((k.up * z, k.down * z), z);
                    (a + pc.fmt.raise, d - pc.fmt.raise)
                }
            };
            up = up.max(a);
            down = down.max(d);
            if !matches!(pc.kind, P::Shape(_)) {
                text = (text.0.max(a), text.1.max(d));
            }
        }
        // The mark only counts when it stands alone.
        if up + down <= 0.0 {
            let mark = even(prep.mark, p.mark.size);
            up = up.max(mark.0);
            down = down.max(mark.1);
            text = (text.0.max(mark.0), text.1.max(mark.1));
        }
        let h = up + down;
        let size = text.0 + text.1;
        match p.fmt.line {
            Line::Auto(m) if m >= 1.0 => (up, h + size * (m - 1.0)),
            Line::Auto(m) => (up - size * (1.0 - m), h - size * (1.0 - m)),
            Line::AtLeast(v) => (up + (v - h).max(0.0), h.max(v)),
            Line::Exactly(v) => (v * 0.8, v),
            Line::Slide(m) => (up + size * (m - 1.0), h + size * (m - 1.0)),
        }
    }

    /// The headers and footers of a finished page, and its notes.
    fn margins(&mut self, p: &PageBuild) -> Vec<Op> {
        let s = &self.doc.sections[p.sect];
        self.page = p.number;
        self.page_format = s.number_format.clone();
        let mut out = Vec::new();
        for (parts, head) in [(&s.headers, true), (&s.footers, false)] {
            let Some(items) = self.which(s, parts, p.first, p.number) else { continue };
            let (y, strip) = self.margin(s, items, head);
            out.extend(strip.ops.iter().map(|o| moved(o, s.left, y)));
        }
        out
    }

    fn which<'a>(&self, s: &Section, parts: &'a [Option<Rc<Vec<Item>>>; 3], first: bool, number: u32) -> Option<&'a Rc<Vec<Item>>> {
        if first && s.title_page {
            parts[1].as_ref()
        } else if self.doc.even_odd && number % 2 == 0 {
            parts[2].as_ref()
        } else {
            parts[0].as_ref()
        }
    }

    fn margin(&mut self, s: &'d Section, items: &'d [Item], head: bool) -> (f32, Strip) {
        let w = s.w - s.left - s.right;
        let mut o = Origin { x: s.left, y: s.header, w: s.w, h: s.h, left: s.left, right: s.right, top: s.top.abs(), bottom: s.bottom.abs() };
        let strip = Flow::strip(self, items, w, Some(o));
        if head {
            return (s.header, strip);
        }
        let y = s.h - s.footer - strip.h;
        o.y = y;
        let strip = Flow::strip(self, items, w, Some(o));
        (y, strip)
    }

    /// First and last line of the text on a page.
    fn frame(&mut self, s: &'d Section, first: bool, number: u32) -> (f32, f32) {
        let (mut top, mut bottom) = (s.top.abs(), s.h - s.bottom.abs());
        if s.top >= 0.0
            && let Some(items) = self.which(s, &s.headers, first, number)
        {
            let h = self.margin(s, items, true).1.h;
            top = top.max(s.header + h);
        }
        if s.bottom >= 0.0
            && let Some(items) = self.which(s, &s.footers, first, number)
        {
            bottom = bottom.min(self.margin(s, items, false).0);
        }
        if bottom - top < 40.0 {
            return (s.top.abs().min(s.h / 3.0), (s.h - s.bottom.abs()).max(s.h * 0.6));
        }
        (top, bottom)
    }

    /// The operations that draw a shape.
    fn shape(&mut self, s: &'d Shape, x: f32, y: f32, out: &mut Vec<Op>) {
        if s.turn.abs() > 0.05 {
            // Drawn around its middle, then turned.
            let mut own = Vec::new();
            self.shape_straight(s, -s.w / 2.0, -s.h / 2.0, &mut own);
            out.push(Op::Turn { ops: Rc::new(own), x: x + s.w / 2.0, y: y + s.h / 2.0, angle: s.turn });
        } else {
            self.shape_straight(s, x, y, out);
        }
    }

    fn shape_straight(&mut self, s: &'d Shape, x: f32, y: f32, out: &mut Vec<Op>) {
        match &s.what {
            What::Image { id, crop } => out.push(Op::Image { id: *id, x, y, w: s.w, h: s.h, crop: *crop }),
            What::Box(b) => {
                if b.fill.is_some() || b.line.is_some() {
                    out.push(Op::Shape { outline: b.outline.clone(), x, y, w: s.w, h: s.h, fill: b.fill.clone(), line: b.line, heads: b.heads });
                }
                if b.text.is_empty() || self.depth >= 8 {
                    return;
                }
                let i = b.inset;
                if b.turned != 0.0 {
                    let mut own = Vec::new();
                    let i = if b.turned > 180.0 { [i[3], i[0], i[1], i[2]] } else { [i[1], i[2], i[3], i[0]] };
                    self.boxed(&b.text, -s.h / 2.0, -s.w / 2.0, s.h, s.w, i, b.valign, &mut own);
                    out.push(Op::Turn { ops: Rc::new(own), x: x + s.w / 2.0, y: y + s.h / 2.0, angle: b.turned });
                } else {
                    self.boxed(&b.text, x, y, s.w, s.h, i, b.valign, out);
                }
            }
            What::Group(parts) => {
                for (dx, dy, p) in parts {
                    self.shape(p, x + dx, y + dy, out);
                }
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn boxed(&mut self, text: &'d [Item], x: f32, y: f32, w: f32, h: f32, inset: [f32; 4], valign: VAlign, out: &mut Vec<Op>) {
        let strip = Flow::strip(self, text, (w - inset[1] - inset[3]).max(1.0), None);
        let room = h - inset[0] - inset[2] - strip.h;
        let dy = match valign {
            VAlign::Top => 0.0,
            VAlign::Center => room / 2.0,
            VAlign::Bottom => room,
        };
        out.extend(strip.ops.iter().map(|o| moved(o, x + inset[3], y + inset[0] + dy)));
    }
}

/// Whether a line is the last of its paragraph. The mark goes under a line break.
fn ends(prep: &Prepared, l: &Placed) -> bool {
    l.end.0 >= prep.pieces.len() && l.forced != Some(0)
}

fn slice(s: &Shaped, a: usize, b: usize) -> Shaped {
    let g = &s.glyphs[a.min(s.glyphs.len())..b.min(s.glyphs.len())];
    let from = g.iter().map(|g| g.from).min().unwrap_or(0);
    let to = g.iter().map(|g| g.to).max().unwrap_or(from);
    let text = s.text.get(from as usize..to as usize).unwrap_or("").to_string();
    let glyphs: Vec<Glyph> = g.iter().map(|g| Glyph { from: g.from - from, to: g.to - from, ..*g }).collect();
    Shaped { w: glyphs.iter().map(|g| g.adv).sum(), count: text.chars().count(), text, glyphs }
}

/// Order of the pieces on the screen, from their levels.
fn visual(levels: &[u8]) -> Vec<usize> {
    let mut order: Vec<usize> = (0..levels.len()).collect();
    let max = levels.iter().copied().max().unwrap_or(0);
    for level in (1..=max).rev() {
        let mut i = 0;
        while i < order.len() {
            if levels[order[i]] >= level {
                let from = i;
                while i < order.len() && levels[order[i]] >= level {
                    i += 1;
                }
                order[from..i].reverse();
            } else {
                i += 1;
            }
        }
    }
    order
}

impl<'e, 'd> Flow<'e, 'd> {
    fn new(eng: &'e mut Engine<'d>) -> Self {
        let st = State { page: 0, ops: 0, behind: 0, cuts: 0, zones: 0, notes: 0, note_h: 0.0, col: 0, y: 0.0, top: 0.0, low: 0.0, auto_top: false, at_top: true };
        Flow { eng, pages: Vec::new(), st, sect: 0, left: 0.0, cols: vec![(100.0, 0.0)], strip: false, origin: None, balance: None, wide: 0.0, natural: 0.0, hint: false, inside: false, under: 0.0 }
    }

    pub fn strip(eng: &mut Engine<'d>, items: &'d [Item], w: f32, origin: Option<Origin>) -> Strip {
        Self::strip_of(eng, items, w, origin, false)
    }

    pub fn cell(eng: &mut Engine<'d>, items: &'d [Item], w: f32) -> Strip {
        let bare = match items {
            // The empty paragraph that Word asks for after a table that ends a cell takes no room.
            [rest @ .., Item::Para(p)] if matches!(rest.last(), Some(Item::Table(_))) && p.runs.is_empty() && p.label.is_none() => rest,
            _ => items,
        };
        Self::strip_of(eng, bare, w, None, false)
    }

    fn strip_of(eng: &mut Engine<'d>, items: &'d [Item], w: f32, origin: Option<Origin>, inside: bool) -> Strip {
        if eng.depth > 24 {
            return Strip::default();
        }
        eng.depth += 1;
        let mut f = Flow::new(&mut *eng);
        f.inside = inside;
        f.strip = true;
        f.origin = origin;
        f.cols = vec![(w, 0.0)];
        f.pages.push(PageBuild { w, h: FAR, bottom: FAR, ..Default::default() });
        f.items(items);
        let (h, wide, natural) = (f.st.y, f.wide, f.natural);
        let mut p = f.pages.swap_remove(0);
        eng.depth -= 1;
        if !p.behind.is_empty() {
            let n = p.behind.len();
            p.behind.append(&mut p.ops);
            p.ops = p.behind;
            for c in &mut p.cuts {
                c.ops += n;
            }
        }
        Strip { ops: p.ops, cuts: p.cuts, h, w: wide, natural, notes: p.notes }
    }

    fn body(eng: &'e mut Engine<'d>) -> Vec<PageBuild> {
        let doc = eng.doc;
        eng.endnotes.clear();
        let mut f = Flow::new(eng);
        f.hint = doc.hints;
        for (i, s) in doc.sections.iter().enumerate() {
            f.sect = i;
            let same = f.pages.last().is_some_and(|p| close(p.w, s.w) && close(p.h, s.h));
            f.left = s.left;
            if s.start == Start::Continuous && same {
                f.st.y = f.st.low.max(f.st.y);
                f.st.top = f.st.y;
                f.st.col = 0;
                f.cols = s.cols.clone();
            } else {
                f.cols = s.cols.clone();
                let n = s.first_number.unwrap_or_else(|| f.pages.last().map_or(1, |p| p.number + 1));
                if i > 0 && (s.start == Start::Even && n % 2 == 1 || s.start == Start::Odd && n % 2 == 0) {
                    f.page(None);
                }
                f.page(Some(true));
            }
            let from = f.mark();
            f.items(&s.items);
            if i + 1 == doc.sections.len() {
                f.endnotes();
            }
            let next = doc.sections.get(i + 1);
            if s.cols.len() > 1 && next.is_some_and(|n| n.start == Start::Continuous) {
                f.even_out(from, &s.items);
            }
            f.st.low = f.st.low.max(f.st.y);
            f.rules(from, s);
            if s.valign != VAlign::Top {
                f.center(from, s);
            }
        }
        f.close_notes();
        f.pages
    }

    /// The same height for all the columns of the last page of a section.
    fn even_out(&mut self, from: State, items: &'d [Item]) {
        let page = self.st.page;
        let top = if page == from.page { from.top } else { self.pages[page].top };
        let (mut low, mut high) = (0.0, self.pages[page].bottom - top);
        for _ in 0..9 {
            let mid = (low + high) / 2.0;
            self.restore(from);
            self.balance = Some((page, top + mid));
            self.items(items);
            if self.st.page > page || self.pages.len() > page + 1 { low = mid } else { high = mid }
        }
        self.restore(from);
        self.balance = Some((page, top + high + 0.5));
        self.items(items);
        self.balance = None;
    }

    /// Lines between columns.
    fn rules(&mut self, from: State, s: &Section) {
        if !s.col_line || s.cols.len() < 2 {
            return;
        }
        for p in from.page..=self.st.page {
            let y0 = if p == from.page { from.top } else { self.pages[p].top };
            let y1 = if p == self.st.page { self.st.low } else { self.pages[p].bottom };
            let mut x = s.left;
            for (w, gap) in &s.cols[..s.cols.len() - 1] {
                let at = x + w + gap / 2.0;
                x += w + gap;
                self.pages[p].ops.push(Op::Line { a: (at, y0), b: (at, y1), width: 0.5, color: [0; 3], kind: BorderKind::Single });
            }
        }
    }

    fn center(&mut self, from: State, s: &Section) {
        let p = &mut self.pages[self.st.page];
        let start = if self.st.page == from.page { from.ops } else { 0 };
        let room = (p.bottom - self.st.low).max(0.0) * if s.valign == VAlign::Center { 0.5 } else { 1.0 };
        for o in &mut p.ops[start..] {
            *o = moved(o, 0.0, room);
        }
    }

    pub fn mark(&self) -> State {
        let p = &self.pages[self.st.page];
        State { ops: p.ops.len(), behind: p.behind.len(), cuts: p.cuts.len(), zones: p.zones.len(), notes: p.notes.len(), note_h: p.note_h, ..self.st }
    }

    pub fn restore(&mut self, s: State) {
        self.pages.truncate(s.page + 1);
        let p = &mut self.pages[s.page];
        p.ops.truncate(s.ops);
        p.behind.truncate(s.behind);
        p.cuts.truncate(s.cuts);
        p.zones.truncate(s.zones);
        p.notes.truncate(s.notes);
        p.note_h = s.note_h;
        self.st = s;
    }

    /// Starts a page; an empty one when a section must start on the other side.
    fn page(&mut self, start: Option<bool>) {
        let s = &self.eng.doc.sections[self.sect];
        let first = start == Some(true);
        let number = match (first, s.first_number) {
            (true, Some(n)) => n,
            _ => self.pages.last().map_or(1, |p| p.number + 1),
        };
        self.eng.page = number;
        self.eng.page_format.clone_from(&s.number_format);
        let (top, bottom) = self.eng.frame(s, first, number);
        self.under = 0.0;
        self.pages.push(PageBuild { w: s.w, h: s.h, sect: self.sect, number, first, top, bottom, ..Default::default() });
        self.st.page = self.pages.len() - 1;
        self.st.col = 0;
        self.st.y = top;
        self.st.top = top;
        self.st.low = top;
        self.st.at_top = true;
        self.st.auto_top = false;
    }

    /// Goes to the next column, or to the next page.
    pub fn advance(&mut self, auto: bool, page: bool) {
        self.st.low = self.st.low.max(self.st.y);
        if !page && self.st.col + 1 < self.cols.len() {
            self.st.col += 1;
            self.st.y = self.st.top;
            self.st.at_top = true;
        } else {
            self.page(Some(false));
        }
        self.st.auto_top = auto;
    }

    /// Left side and width of the column.
    pub fn column(&self) -> (f32, f32) {
        let x: f32 = self.cols[..self.st.col].iter().map(|c| c.0 + c.1).sum();
        (self.left + x, self.cols[self.st.col].0)
    }

    pub fn bottom(&self) -> f32 {
        let p = &self.pages[self.st.page];
        let b = p.bottom - p.note_h;
        match self.balance {
            Some((page, y)) if page == self.st.page => b.min(y),
            _ => b,
        }
    }

    /// Height of the text on this page.
    pub fn height(&self) -> f32 {
        let p = &self.pages[self.st.page];
        p.bottom - p.top
    }

    pub fn push(&mut self, op: Op) {
        self.pages[self.st.page].ops.push(op);
    }

    pub fn ops(&mut self) -> &mut Vec<Op> {
        &mut self.pages[self.st.page].ops
    }

    pub fn cut(&mut self, y0: f32, y1: f32) {
        if self.strip {
            let p = &mut self.pages[self.st.page];
            p.cuts.push(Cut { y0, y1, ops: p.ops.len() });
        }
    }

    pub fn grow(&mut self, x: f32) {
        self.wide = self.wide.max(x);
    }

    pub fn items(&mut self, items: &'d [Item]) {
        let mut i = 0;
        while i < items.len() {
            match &items[i] {
                Item::Para(p) if p.fmt.frame.is_some() && !self.inside => {
                    let mut end = i + 1;
                    while matches!(items.get(end), Some(Item::Para(q)) if q.fmt.frame == p.fmt.frame) {
                        end += 1;
                    }
                    let next = items[end..].iter().find_map(|i| if let Item::Para(p) = i { Some(p) } else { None });
                    self.framed(&items[i..end], p, next);
                    i = end;
                }
                Item::Para(p) => {
                    let near = |i: Option<&'d Item>| match i {
                        Some(Item::Para(p)) if p.fmt.frame.is_none() => Some(p),
                        _ => None,
                    };
                    let prev = near(i.checked_sub(1).and_then(|i| items.get(i)));
                    // Paragraphs to be kept on the page of the next one are placed with it.
                    let chained = i > 0 && self.keeps(&items[i - 1]);
                    let need = if chained { 0.0 } else { self.need(items, i) };
                    let next = near(items.get(i + 1));
                    self.para(p, prev, next, need, i + 1 == items.len());
                    i += 1;
                }
                Item::Table(t) => {
                    self.under = 0.0;
                    self.table(t);
                    i += 1;
                }
            }
        }
    }

    fn keeps(&self, i: &Item) -> bool {
        match i {
            Item::Para(p) => p.fmt.keep_next,
            Item::Table(_) => false,
        }
    }

    /// Room that must be left on the page for this item to start there.
    fn need(&mut self, items: &'d [Item], i: usize) -> f32 {
        if self.strip {
            return 0.0;
        }
        let w = self.column().1;
        let mut sum = 0.0;
        let mut before: Option<&Para> = None;
        for item in &items[i..] {
            match item {
                Item::Para(p) => {
                    let h = self.eng.heights(p, w);
                    let all: f32 = h.iter().sum();
                    if let Some(q) = before {
                        sum += gap(q, p, self.eng.doc.add_up);
                    }
                    if p.fmt.keep_next && !std::ptr::eq(item, items.last().unwrap()) {
                        sum += all;
                        before = Some(p);
                        continue;
                    }
                    sum += if p.fmt.keep_lines || h.len() <= 3 && p.fmt.widow {
                        all
                    } else {
                        h.iter().take(if p.fmt.widow { 2 } else { 1 }).sum()
                    };
                }
                Item::Table(t) => sum += if before.is_some() { self.first_row(t, w) } else { 0.0 },
            }
            break;
        }
        sum
    }

    /// Old text frames and drop capitals.
    fn framed(&mut self, items: &'d [Item], p: &'d Para, next: Option<&'d Para>) {
        let f = p.fmt.frame.clone().unwrap();
        let (cx, cw) = self.column();
        let mut s = Flow::strip_of(self.eng, items, f.w.unwrap_or(cw), None, true);
        let w = f.w.unwrap_or(s.natural + 0.1).min(cw);
        if f.w.is_none() && w < cw {
            s = Flow::strip_of(self.eng, items, w, None, true);
        }
        let mut h = f.h.unwrap_or(0.0).max(s.h);
        let (x, y) = if let Some(n) = f.drop_lines {
            if let Some(q) = next {
                let lines = self.eng.heights(q, cw - w);
                h = h.min(lines.iter().take(n as usize).sum::<f32>() + 1.0);
            }
            if self.st.y + h > self.bottom() && !self.st.at_top {
                self.advance(true, false);
            }
            (cx, self.st.y)
        } else {
            self.place(f.x, f.y, w, h, self.st.y)
        };
        let out: Vec<Op> = s.ops.iter().map(|o| moved(o, x, y)).collect();
        self.ops().extend(out);
        self.zone(x, y, w, h, [0.0, f.gap, 0.0, f.gap], if f.beside || f.drop_lines.is_some() { Wrap::Square } else { Wrap::TopBottom });
    }

    /// Where something placed freely stands on the page.
    pub fn place(&self, x: Place, y: Place, w: f32, h: f32, para: f32) -> (f32, f32) {
        let (cx, cw) = self.column();
        let s = &self.eng.doc.sections[self.sect];
        let (o, page) = match (self.strip, self.origin) {
            (true, Some(o)) => (o, true),
            (true, None) => (Origin { x: 0.0, y: 0.0, w: cw, h: 0.0, left: 0.0, right: 0.0, top: 0.0, bottom: 0.0 }, false),
            _ => (Origin { x: 0.0, y: 0.0, w: s.w, h: s.h, left: s.left, right: s.right, top: s.top.abs(), bottom: s.bottom.abs() }, true),
        };
        let pick = |p: Place, span: &dyn Fn(From) -> (f32, f32), size: f32| match p {
            Place::At(f, v) => span(f).0 + v,
            Place::Align(f, a) => {
                let (from, len) = span(f);
                from + (len - size)
                    * match a {
                        Align::Center => 0.5,
                        Align::Right => 1.0,
                        _ => 0.0,
                    }
            }
            Place::Middle(f, k) => {
                let (from, len) = span(f);
                from + len * k
            }
        };
        let px = pick(
            x,
            &|f| match f {
                From::Page => (-o.x, o.w),
                From::Margin => (o.left - o.x, o.w - o.left - o.right),
                _ => (cx, cw),
            },
            w,
        );
        let mut py = pick(
            y,
            &|f| match f {
                From::Page if page => (-o.y, o.h),
                From::Margin if page => (o.top - o.y, o.h - o.top - o.bottom),
                _ => (para, 0.0),
            },
            h,
        );
        if !self.strip && py + h > s.h {
            py = (s.h - h).max(0.0);
        }
        (px, py)
    }

    pub fn zone(&mut self, x: f32, y: f32, w: f32, h: f32, d: [f32; 4], wrap: Wrap) {
        if wrap != Wrap::None {
            self.pages[self.st.page].zones.push(Zone { x0: x - d[3], y0: y - d[0], x1: x + w + d[1], y1: y + h + d[2], full: wrap == Wrap::TopBottom });
        }
    }

    /// Bottom of what already stands where something should go.
    pub fn blocked(&self, x: f32, y: f32, w: f32, h: f32) -> Option<f32> {
        let z = self.pages[self.st.page].zones.iter().filter(|z| z.x0 < x + w - 0.1 && z.x1 > x + 0.1 && z.y0 < y + h - 0.1 && z.y1 > y + 0.1);
        z.map(|z| z.y1).reduce(f32::max)
    }

    fn float(&mut self, f: &'d Float, para: f32) {
        let (w, h) = (f.shape.w, f.shape.h);
        let (x, y) = self.place(f.x, f.y, w, h, para);
        let mut out = Vec::new();
        self.eng.shape(&f.shape, x, y, &mut out);
        let p = &mut self.pages[self.st.page];
        if f.behind { p.behind.extend(out) } else { p.ops.extend(out) }
        self.zone(x, y, w, h, f.dist, f.wrap);
    }

    /// The parts of a line left free by what is placed on the page.
    fn free(&self, y: f32, h: f32, x0: f32, x1: f32) -> std::result::Result<Vec<(f32, f32)>, f32> {
        let mut out = vec![(x0, x1)];
        let mut next = FAR;
        for z in &self.pages[self.st.page].zones {
            if z.y1 <= y + 0.05 || z.y0 >= y + h - 0.05 {
                continue;
            }
            next = next.min(z.y1);
            if z.full {
                return Err(z.y1);
            }
            out = out
                .into_iter()
                .flat_map(|(a, b)| {
                    if z.x1 <= a || z.x0 >= b {
                        vec![(a, b)]
                    } else {
                        vec![(a, z.x0), (z.x1, b)]
                    }
                })
                .collect();
        }
        if next == FAR {
            return Ok(out);
        }
        // Word leaves alone the places narrower than an inch.
        out.retain(|(a, b)| b - a >= 72.0f32.min((x1 - x0) * 0.9));
        if out.is_empty() { Err(next + 0.1) } else { Ok(out) }
    }

    fn para(&mut self, p: &'d Para, prev: Option<&'d Para>, next: Option<&'d Para>, need: f32, last_item: bool) {
        let prep = self.eng.prepare(p);
        let f = &p.fmt;
        if f.page_before && !self.strip && !(self.st.at_top && self.st.col == 0) {
            self.advance(false, true);
        }
        let mut before = before(prev, p);
        if !self.eng.doc.add_up {
            before = (before - self.under).max(0.0);
        }
        self.under = 0.0;
        if self.st.auto_top && self.st.at_top {
            before = 0.0;
        }
        let joined = prev.is_some_and(|q| same_box(&q.fmt, f));
        let follows = next.is_some_and(|q| same_box(f, &q.fmt));
        let border = |i: usize| f.borders[i].flatten();
        let (top, bottom) = (border(0).filter(|_| !joined), border(2).filter(|_| !follows));
        let between = border(4).filter(|_| joined);
        let head = top.or(between).map_or(0.0, |b| b.width + b.space);
        let tail = bottom.map_or(0.0, |b| b.width + b.space);
        if need > 0.0 && !self.st.at_top {
            let left = self.bottom() - self.st.y - before - head;
            let page = &self.pages[self.st.page];
            if left < need && need + before <= page.bottom - page.top {
                self.advance(true, false);
                before = 0.0;
            }
        }
        // Word wrote down that its page ended here.
        if self.hint && !self.st.at_top && matches!(prep.pieces.first(), Some(Piece { kind: P::Hint, .. })) && self.near_end() {
            self.advance(true, false);
            before = 0.0;
        }
        let (cx, cw) = self.column();
        let boxed = f.shade.is_some() || (0..4).any(|i| border(i).is_some());
        let mut seg = self.st.y + if joined { 0.0 } else { before };
        self.st.y += before + head;
        let mut hold = self.ops().len();
        if boxed {
            self.push(Op::Nothing);
        }
        if prep.floats {
            let y = self.st.y - head;
            for pc in &prep.pieces {
                if let P::Float(fl) = &pc.kind {
                    self.float(fl, y);
                }
            }
        }
        if let Some(level) = f.outline.filter(|_| !self.strip) {
            let text: String = p.runs.iter().filter_map(|r| if let Kind::Text(t) = &r.kind { Some(t.as_str()) } else { None }).collect();
            if !text.trim().is_empty() {
                let y = self.st.y;
                self.push(Op::Heading { y, level, text: text.trim().to_string() });
            }
        }
        let start = self.mark();
        let mut marks: Vec<(State, (usize, usize))> = Vec::new();
        let mut at = (0, 0);
        let mut first = true;
        let mut first_top = true;
        let guess = prep.mark.0 + prep.mark.1;
        let mut moved_whole = false;
        loop {
            let (_, w) = self.column();
            let y = self.st.y;
            let areas = match self.free(y, guess, 0.0 + self.column().0, self.column().0 + w) {
                Ok(a) => a,
                Err(y) => {
                    if y < self.bottom() || self.strip {
                        self.st.y = y;
                    } else {
                        self.advance(true, false);
                    }
                    continue;
                }
            };
            let col = self.column().0;
            let mut height = 0.0f32;
            let mut placed = Vec::new();
            let mut to = at;
            let mut forced = None;
            for (a, b) in areas {
                let l = self.eng.line(p, &prep, to, a - col, b - col, first && to == at);
                // Beside a drawing, an unbreakable word may ask for a wider place.
                let last = ends(&prep, &l);
                let (up, h) = self.eng.line_height(p, &prep, &l);
                height = height.max(h);
                to = l.end;
                forced = l.forced;
                placed.push((l, a - col, b - col, up, last));
                if last || forced.is_some() {
                    break;
                }
            }
            let last = placed.last().is_some_and(|l| l.4);
            let notes = self.new_notes(&prep, at, to);
            let extra: f32 = notes.iter().map(|n| n.1).sum();
            let full = self.st.y + height + extra + if last { tail } else { 0.0 } > self.bottom() + 0.05;
            let solid = placed.iter().any(|l| l.0.solid) || forced.is_none();
            let wants = self.hint && !first && !self.st.at_top && self.hinted(&prep, at, to) && self.near_end();
            if (full && solid || wants) && !self.st.at_top && !self.strip {
                let n = marks.iter().filter(|m| m.0.page == self.st.page && m.0.col == self.st.col).count();
                if f.widow && !wants && !first && !moved_whole {
                    // Neither a single first line nor a single last line alone.
                    if n == 1 && marks.len() == 1 || last && n == 2 && marks.len() == 2 || f.keep_lines && n == marks.len() {
                        self.restore(start);
                        marks.clear();
                        at = (0, 0);
                        first = true;
                        moved_whole = true;
                    } else if last && n > 2 {
                        let (s, a) = marks.pop().unwrap();
                        self.restore(s);
                        at = a;
                    }
                }
                if !first && boxed {
                    let y = self.st.y;
                    self.fill_box(p, hold, seg, y, top.or(between).filter(|_| first_top), None, cx, cw);
                    first_top = false;
                }
                self.advance(true, false);
                if boxed {
                    if first {
                        self.st.y += head;
                    }
                    hold = self.ops().len();
                    seg = self.st.y - if first { head } else { 0.0 };
                    self.push(Op::Nothing);
                }
                continue;
            }
            marks.push((self.mark(), at));
            self.add_notes(notes);
            for (l, a, b, up, last) in &placed {
                self.draw(p, &prep, l, self.column().0 + a, *b - *a, first && std::ptr::eq(l, &placed[0].0), *up, height, *last);
            }
            let y = self.st.y;
            self.st.y += height;
            self.st.at_top = false;
            self.cut(y, y + height);
            first = false;
            at = to;
            match forced {
                Some(k @ 1..) if !self.strip => {
                    if boxed {
                        let y = self.st.y;
                        self.fill_box(p, hold, seg, y, top.filter(|_| first_top), None, cx, cw);
                        first_top = false;
                    }
                    if !solid && placed.iter().all(|l| !l.0.solid) && close(y, self.pages[self.st.page].top) && marks.len() > 1 {
                        self.st.y = y;
                    }
                    self.advance(false, k == 1);
                    if boxed {
                        hold = self.ops().len();
                        seg = self.st.y;
                        self.push(Op::Nothing);
                    }
                    if last {
                        // Nothing after the break: the mark stays on the page it ends.
                        return;
                    }
                }
                _ => {}
            }
            if last {
                break;
            }
        }
        self.st.y += tail;
        let after = match next {
            Some(q) => after(p, q),
            None if last_item && (f.auto_after || f.contextual) && self.strip => 0.0,
            None => f.after,
        };
        let end = self.st.y;
        self.st.y += after;
        self.under = after;
        if boxed {
            let to = if follows { self.st.y } else { end };
            self.fill_box(p, hold, seg, to, top.or(between).filter(|_| first_top), bottom, self.column().0, self.column().1);
        }
    }

    /// Close enough to the end of the page for a page break noted by Word to be trusted.
    fn near_end(&self) -> bool {
        let p = &self.pages[self.st.page];
        self.cols.len() == 1 && self.bottom() - self.st.y < (p.bottom - p.top) * 0.12
    }

    fn hinted(&self, prep: &Prepared<'d>, a: (usize, usize), b: (usize, usize)) -> bool {
        let v = &prep.pieces[a.0..b.0.min(prep.pieces.len())];
        v.iter().position(|p| matches!(p.kind, P::Hint)).is_some_and(|i| i * 2 <= v.len())
    }

    #[allow(clippy::too_many_arguments)]
    fn fill_box(&mut self, p: &Para, hold: usize, y0: f32, y1: f32, top: Option<Border>, bottom: Option<Border>, cx: f32, cw: f32) {
        let f = &p.fmt;
        let side = |i: usize| f.borders[i].flatten();
        let (mut x0, mut x1) = (cx + f.left + f.first.min(0.0), cx + cw - f.right);
        if let Some(b) = side(1) {
            x0 -= b.space + b.width / 2.0;
        }
        if let Some(b) = side(3) {
            x1 += b.space + b.width / 2.0;
        }
        let mut ops = Vec::new();
        if let Some(color) = f.shade {
            ops.push(Op::Rect { x: x0, y: y0, w: x1 - x0, h: y1 - y0, color });
        }
        let mut line = |b: Option<Border>, a: (f32, f32), z: (f32, f32)| {
            if let Some(b) = b {
                ops.push(Op::Line { a, b: z, width: b.width, color: b.color, kind: b.kind });
            }
        };
        let (yt, yb) = (y0 + top.map_or(0.0, |b| b.width / 2.0), y1 - bottom.map_or(0.0, |b| b.width / 2.0));
        line(top, (x0, yt), (x1, yt));
        line(bottom, (x0, yb), (x1, yb));
        line(side(1), (x0, y0), (x0, y1));
        line(side(3), (x1, y0), (x1, y1));
        self.ops()[hold] = Op::Group(Rc::new(ops), 0.0, 0.0);
    }

    fn new_notes(&mut self, prep: &Prepared<'d>, a: (usize, usize), b: (usize, usize)) -> Vec<(Rc<str>, f32)> {
        let keys = prep.pieces[a.0..b.0.min(prep.pieces.len())].iter().filter_map(|p| if let P::Note(k) = &p.kind { Some(k) } else { None });
        self.measure_notes(keys)
    }

    pub fn add_notes(&mut self, notes: Vec<(Rc<str>, f32)>) {
        for (key, h) in notes {
            let page = &mut self.pages[self.st.page];
            page.note_h += h;
            page.notes.push(key);
        }
    }

    /// The notes that are not on the page yet, and the room they take.
    pub fn measure_notes<'k>(&mut self, keys: impl Iterator<Item = &'k Rc<str>>) -> Vec<(Rc<str>, f32)> {
        let mut out: Vec<(Rc<str>, f32)> = Vec::new();
        for key in keys {
            if key.starts_with("endnote") {
                if !self.eng.endnotes.contains(key) {
                    self.eng.endnotes.push(key.clone());
                }
                continue;
            }
            if self.pages[self.st.page].notes.contains(key) || out.iter().any(|o| o.0 == *key) {
                continue;
            }
            if self.strip {
                self.pages[self.st.page].notes.push(key.clone());
                continue;
            }
            let w = self.column().1;
            if !self.eng.notes.contains_key(key) {
                let Some(items) = self.eng.doc.notes.get(&**key) else { continue };
                let s = Flow::strip(self.eng, items, w, None);
                self.eng.notes.insert(key.clone(), Rc::new(s));
            }
            let mut h = self.eng.notes[key].h;
            if self.pages[self.st.page].notes.is_empty() && out.is_empty() {
                h += SEPARATOR;
            }
            out.push((key.clone(), h));
        }
        out
    }

    /// Draws the notes at the foot of their pages.
    fn close_notes(&mut self) {
        for p in &mut self.pages {
            if p.notes.is_empty() {
                continue;
            }
            let left = self.eng.doc.sections[p.sect].left;
            let mut y = p.bottom - p.note_h;
            p.ops.push(Op::Line { a: (left, y + SEPARATOR * 0.6), b: (left + 144.0, y + SEPARATOR * 0.6), width: 0.5, color: [0; 3], kind: BorderKind::Single });
            y += SEPARATOR;
            for k in &p.notes {
                let s = &self.eng.notes[k];
                p.ops.extend(s.ops.iter().map(|o| moved(o, left, y)));
                y += s.h;
            }
        }
    }

    fn endnotes(&mut self) {
        let keys = std::mem::take(&mut self.eng.endnotes);
        if keys.is_empty() {
            return;
        }
        let (x, _) = self.column();
        if self.st.y + SEPARATOR * 2.0 > self.bottom() {
            self.advance(true, false);
        }
        let y = self.st.y + SEPARATOR * 0.6;
        self.push(Op::Line { a: (x, y), b: (x + 144.0, y), width: 0.5, color: [0; 3], kind: BorderKind::Single });
        self.st.y += SEPARATOR;
        for k in &keys {
            if let Some(items) = self.eng.doc.notes.get(&**k) {
                self.items(items);
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn draw(&mut self, p: &'d Para, prep: &Prepared<'d>, l: &Placed, x0: f32, width: f32, first: bool, up: f32, height: f32, last: bool) {
        let f = &p.fmt;
        let v = &prep.pieces;
        let top = self.st.y;
        let base = top + up;
        let indent = f.left + if first { f.first + prep.label_shift } else { 0.0 };
        // Trailing spaces are neither drawn nor stretched.
        let mut end = l.parts.len();
        while end > 0 && matches!(v[l.parts[end - 1].0].kind, P::Space(_) | P::Line | P::Page | P::Column | P::Hint | P::Float(_) | P::Note(_)) {
            end -= 1;
        }
        let parts = &l.parts[..end];
        let room = width - f.right - indent - l.w;
        let stretch = f.align == Align::Distribute || f.align == Align::Justify && !last;
        let after_tab = parts.iter().rposition(|p| matches!(v[p.0].kind, P::Tab | P::MarginTab(_))).map_or(0, |i| i + 1);
        let mut gap = 0.0;
        let mut shift = 0.0;
        if stretch && (room > 0.0 || l.w > 0.0 && room > -20.0) {
            let n: usize = parts[after_tab..].iter().map(|p| if let P::Space(s) = &v[p.0].kind { s.count } else { 0 }).sum();
            if n > 0 {
                gap = room / n as f32;
            }
        } else if after_tab == 0 || !matches!(f.align, Align::Left | Align::Justify) {
            shift = match f.align {
                Align::Center => room / 2.0,
                Align::Right => room,
                _ => 0.0,
            }
            .max(-indent.max(0.0));
        }
        let total = l.w + if gap != 0.0 { room } else { 0.0 };
        let mut x = x0 + indent + shift;
        if f.rtl {
            x = x0 + width - indent - shift - total;
        }
        self.grow(x + total);
        self.natural = self.natural.max(indent.max(0.0) + l.w + f.right);
        let order: Vec<usize> = if prep.bidi { visual(&parts.iter().map(|p| v[p.0].level).collect::<Vec<_>>()) } else { (0..parts.len()).collect() };
        let mut text: Option<TextOp> = None;
        let mut pen = 0.0;
        // Marks that run over several pieces: x, end, piece.
        let mut run: Option<(f32, f32, usize)> = None;
        let mut over = Vec::new();
        let mut under = Vec::new();
        let flush = |eng: &Engine, run: &mut Option<(f32, f32, usize)>, ops: &mut Vec<Op>, back: &mut Vec<Op>| {
            if let Some((a, b, i)) = run.take() {
                decorate(eng, &v[i], a, b, base, top, height, ops, back);
            }
        };
        for i in order {
            let (n, own, mut w) = (&parts[i].0, &parts[i].1, parts[i].2);
            let pc = &v[*n];
            let decorated = pc.fmt.under.is_some() || pc.fmt.strike || pc.fmt.double_strike || pc.fmt.back.is_some() || pc.fmt.border.is_some() || pc.link.is_some();
            match &pc.kind {
                P::Text(s) | P::Space(s) => {
                    let s = own.as_ref().unwrap_or(s);
                    let space = matches!(pc.kind, P::Space(_));
                    let more = if space && i >= after_tab { gap } else { 0.0 };
                    w += more * s.count as f32;
                    let color = pc.fmt.color.unwrap_or_else(|| contrast(pc.fmt.back.or(f.shade)));
                    let y = base - pc.raise;
                    let fits = text.as_ref().is_some_and(|t| {
                        t.face == pc.face && t.size == pc.size && t.scale == pc.fmt.scale && t.color == color && t.opacity == pc.fmt.opacity && close(t.y, y) && close(pen, x) && pc.level % 2 == 0
                    });
                    if !fits {
                        if let Some(t) = text.take() {
                            over.push(Op::Text(t));
                        }
                        text = Some(TextOp { x, y, face: pc.face, size: pc.size, scale: pc.fmt.scale, color, opacity: pc.fmt.opacity, text: String::new(), glyphs: Vec::new() });
                    }
                    let t = text.as_mut().unwrap();
                    let from = t.text.len() as u32;
                    t.text.push_str(&s.text);
                    let k = (pc.fmt.spacing + more) / (pc.size * pc.fmt.scale);
                    t.glyphs.extend(s.glyphs.iter().map(|g| Glyph { from: g.from + from, to: g.to + from, adv: g.adv + if g.adv > 0.0 || space { k } else { 0.0 }, ..*g }));
                    pen = x + w;
                    if pc.level % 2 == 1 {
                        over.push(Op::Text(text.take().unwrap()));
                    }
                }
                P::Tab | P::MarginTab(_) => {
                    // The dots that lead to the next column.
                    let at = x + w - x0;
                    let leader = f.tabs.iter().filter(|t| t.at + 0.1 >= x - x0).find(|t| t.kind != TabKind::Left || close(t.at, at)).and_then(|t| t.leader);
                    if let Some(c) = leader.filter(|_| w > 3.0 && !matches!(pc.kind, P::MarginTab(_))) {
                        let s = self.eng.fonts.shape(pc.face, &c.to_string(), false, false);
                        let step = s.w * pc.size;
                        if step > 0.1 {
                            let from = ((x + step * 0.5) / step).ceil() * step;
                            let n = ((x + w - from) / step).floor().max(0.0) as usize;
                            if n > 0 {
                                let mut t = TextOp { x: from, y: base, face: pc.face, size: pc.size, scale: 1.0, color: pc.fmt.color.unwrap_or([0; 3]), opacity: pc.fmt.opacity, text: String::new(), glyphs: Vec::new() };
                                for _ in 0..n {
                                    let from = t.text.len() as u32;
                                    t.text.push(c);
                                    t.glyphs.extend(s.glyphs.iter().map(|g| Glyph { from, to: from + c.len_utf8() as u32, ..*g }));
                                }
                                over.push(Op::Text(t));
                            }
                        }
                    }
                }
                P::Shape(s) => {
                    self.eng.shape(s, x, base - pc.raise - s.h, &mut over);
                    if let Some(url) = &pc.link {
                        over.push(Op::Link { x, y: base - s.h, w: s.w, h: s.h, url: url.clone() });
                    }
                }
                _ => {}
            }
            let joins = matches!(&run, Some((_, b, j)) if close(*b, x) && alike(&v[*j], pc));
            if !joins {
                flush(self.eng, &mut run, &mut over, &mut under);
            }
            if decorated && w > 0.0 && !matches!(pc.kind, P::Shape(_)) && !(matches!(pc.kind, P::Space(_)) && matches!(pc.fmt.under, Some((Under::Words, _)))) {
                match &mut run {
                    Some(r) => r.1 = x + w,
                    None => run = Some((x, x + w, *n)),
                }
            }
            x += w;
        }
        flush(self.eng, &mut run, &mut over, &mut under);
        if let Some(t) = text {
            over.push(Op::Text(t));
        }
        for t in f.tabs.iter().filter(|t| t.kind == TabKind::Bar) {
            let x = x0 + t.at;
            under.push(Op::Line { a: (x, top), b: (x, top + height), width: 0.75, color: [0; 3], kind: BorderKind::Single });
        }
        let ops = self.ops();
        ops.extend(under);
        ops.extend(over);
    }
}

const SEPARATOR: f32 = 13.0;

/// Text without a colour of its own is white on a dark ground.
fn contrast(back: Option<Rgb>) -> Rgb {
    match back {
        Some([r, g, b]) if (r as u32 * 299 + g as u32 * 587 + b as u32 * 114) / 1000 < 60 => [255; 3],
        _ => [0; 3],
    }
}

fn alike(a: &Piece, b: &Piece) -> bool {
    let (x, y) = (&a.fmt, &b.fmt);
    Rc::ptr_eq(x, y) && a.link == b.link
        || x.under == y.under && x.strike == y.strike && x.double_strike == y.double_strike && x.back == y.back && x.border == y.border && x.color == y.color && x.opacity == y.opacity && x.size == y.size && a.link == b.link && a.raise == b.raise
}

/// Underlines, strokes, highlights, frames and links of a piece of text.
#[allow(clippy::too_many_arguments)]
fn decorate(eng: &Engine, p: &Piece, a: f32, b: f32, base: f32, top: f32, height: f32, ops: &mut Vec<Op>, back: &mut Vec<Op>) {
    let f = &p.fmt;
    let face = &eng.fonts.faces[p.face];
    let color = f.color.unwrap_or([0; 3]);
    let z = f.size;
    if let Some(c) = f.back {
        let (y0, y1) = ((base - face.up * z).max(top), (base + face.down * z).min(top + height));
        back.push(Op::Rect { x: a, y: y0, w: b - a, h: y1 - y0, color: c });
    }
    let mut marks = Vec::new();
    if let Some((kind, c)) = f.under {
        let w = face.under.1 * z;
        let y = base - face.under.0 * z;
        let color = c.unwrap_or(color);
        let mut line = |y: f32, width: f32, kind| marks.push(Op::Line { a: (a, y), b: (b, y), width, color, kind });
        match kind {
            Under::Double => {
                line(y, w * 0.8, BorderKind::Single);
                line(y + w * 2.0, w * 0.8, BorderKind::Single);
            }
            Under::Thick => line(y, w * 2.0, BorderKind::Single),
            Under::Dotted => line(y, w, BorderKind::Dotted),
            Under::Dashed => line(y, w, BorderKind::Dashed),
            _ => line(y, w, BorderKind::Single),
        }
    }
    if f.strike || f.double_strike {
        let w = face.strike.1 * z;
        let y = base - p.raise - face.strike.0 * p.size;
        let mut line = |y: f32| marks.push(Op::Line { a: (a, y), b: (b, y), width: w, color, kind: BorderKind::Single });
        if f.double_strike {
            line(y - w);
            line(y + w);
        } else {
            line(y);
        }
    }
    if f.opacity >= 1.0 {
        ops.append(&mut marks);
    } else if f.opacity > 0.0 && !marks.is_empty() {
        ops.push(Op::Within { ops: Rc::new(marks), x: 0.0, y: 0.0, clip: None, mirror: (false, false), opacity: f.opacity });
    }
    if let Some(e) = f.border {
        let (y0, y1) = (base - face.up * z - e.space, base + face.down * z + e.space);
        for (p, q) in [((a, y0), (b, y0)), ((b, y0), (b, y1)), ((b, y1), (a, y1)), ((a, y1), (a, y0))] {
            ops.push(Op::Line { a: p, b: q, width: e.width, color: e.color, kind: e.kind });
        }
    }
    if let Some(url) = &p.link {
        ops.push(Op::Link { x: a, y: base - face.up * z, w: b - a, h: (face.up + face.down) * z, url: url.clone() });
    }
}

fn same_list(a: &ParaFmt, b: &ParaFmt) -> bool {
    matches!((&a.num, &b.num), (Some(x), Some(y)) if x.0 == y.0)
}

/// Space kept under a paragraph before the next one.
fn after(a: &Para, b: &Para) -> f32 {
    let none = a.fmt.contextual && a.fmt.style == b.fmt.style || a.fmt.auto_after && same_list(&a.fmt, &b.fmt);
    if none { 0.0 } else { a.fmt.after }
}

fn before(prev: Option<&Para>, p: &Para) -> f32 {
    let f = &p.fmt;
    let none = match prev {
        Some(q) => f.contextual && q.fmt.style == f.style || f.auto_before && same_list(&q.fmt, f),
        None => f.auto_before,
    };
    if none { 0.0 } else { f.before }
}

fn gap(a: &Para, b: &Para, add_up: bool) -> f32 {
    let before = before(Some(a), b);
    let after = after(a, b);
    if add_up { after + before } else { after.max(before) }
}

/// Paragraphs that follow each other in one box.
fn same_box(a: &ParaFmt, b: &ParaFmt) -> bool {
    let any = |f: &ParaFmt| f.shade.is_some() || f.borders.iter().any(|b| matches!(b, Some(Some(_))));
    any(a) && a.borders == b.borders && a.shade == b.shade && close(a.left + a.first.min(0.0), b.left + b.first.min(0.0)) && close(a.right, b.right)
}
