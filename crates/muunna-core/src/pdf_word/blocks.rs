//! From letters at given places to paragraphs that Word lays out at the same places.

use super::names::{family, own};
use super::scan::{Area, Book, FontInfo, Letter, Rule, Sheet};
use super::tables::{self, Grid};
use crate::doc::{is_rtl, mostly_rtl};
use crate::word::fonts::Fonts;
use hayro::kurbo::{Point, Rect};
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::Arc;

/// Several drawings that make one picture.
#[derive(Clone, Default)]
pub struct Fig {
    pub r: Rect,
    pub ops: HashSet<u32>,
    pub pic: Option<usize>,
}

#[derive(Clone, PartialEq, Debug, Default)]
pub struct Look {
    pub family: Rc<str>,
    pub bold: bool,
    pub italic: bool,
    /// Half points.
    pub size: u32,
    pub color: [u8; 3],
    pub under: bool,
    pub strike: bool,
    /// 1 above, 2 below.
    pub shift: u8,
    pub shade: Option<[u8; 3]>,
    pub link: Option<Arc<str>>,
    /// Width of the letters in percent, and space between them in twentieths of a point.
    pub scale: u32,
    pub spacing: i32,
}

#[derive(Clone, Debug)]
pub enum Piece {
    Text(String, Look),
    Tab,
    Break,
    /// The number of the page.
    Page(Look),
    Pic(What, f64, f64),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum What {
    Image(usize),
    Fig(usize),
}

#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub enum Align {
    #[default]
    Left,
    Center,
    Right,
    Both,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Pitch {
    /// Times the height of the font.
    Times(f64),
    Exact(f64),
}

#[derive(Clone, Debug)]
pub struct Stop {
    pub at: f64,
    pub right: bool,
    pub dots: bool,
}

#[derive(Clone, Debug)]
pub struct Para {
    pub pieces: Vec<Piece>,
    pub align: Align,
    /// From the edges of the column.
    pub left: f64,
    pub right: f64,
    pub first: f64,
    pub stops: Vec<Stop>,
    pub pitch: Pitch,
    pub before: f64,
    pub after: f64,
    pub rtl: bool,
    /// The mark in front of the item of a list.
    pub mark: Option<(String, Look)>,
    pub heading: u8,
    /// Look of the paragraph mark.
    pub end: Look,
    pub floats: Vec<Float>,
    /// Height of its lines.
    pub tall: f64,
}

#[derive(Clone, Debug)]
pub enum Block {
    Para(Para),
    Table(Grid),
    NextColumn,
}

#[derive(Clone, Debug)]
pub struct Float {
    pub r: Rect,
    pub kind: Kind,
    pub behind: bool,
    pub z: u32,
}

#[derive(Clone, Debug)]
pub enum Kind {
    Pic(What),
    Area([u8; 3], f32),
    Line(Rule),
    Text(Vec<Block>),
}

#[derive(Clone, Debug, Default)]
pub struct Band {
    pub cols: Vec<(f64, f64)>,
    pub blocks: Vec<Block>,
}

#[derive(Clone, Default, Debug)]
pub struct Head {
    pub key: Vec<(String, i64)>,
    pub blocks: Vec<Block>,
    /// From the edge of the paper.
    pub distance: f64,
}

#[derive(Clone, Default)]
pub struct Page {
    pub w: f64,
    pub h: f64,
    /// Left, top, right, bottom.
    pub margins: [f64; 4],
    pub bands: Vec<Band>,
    pub head: Head,
    pub foot: Head,
    pub figs: Vec<Fig>,
    /// The number written on the page, when it has one.
    pub number: Option<i64>,
}

#[derive(Default)]
pub struct Layout {
    pub pages: Vec<Page>,
    pub fonts: Vec<Rc<str>>,
}

// ---------------------------------------------------------------------------------------------
// Rows

/// Letters in one piece, on one row.
#[derive(Clone, Debug)]
pub struct Seg {
    pub letters: Vec<Letter>,
    pub x0: f64,
    pub x1: f64,
    pub y: f64,
    pub size: f64,
}

impl Seg {
    fn new(letters: Vec<Letter>) -> Seg {
        let mut sizes: Vec<(f64, usize)> = Vec::new();
        for l in letters.iter().filter(|l| l.text != " ") {
            match sizes.iter_mut().find(|s| (s.0 - l.size).abs() < 0.3) {
                Some(s) => s.1 += 1,
                None => sizes.push((l.size, 1)),
            }
        }
        // The larger letters give the size, unless there is only a drop cap.
        let n = letters.len();
        let size = sizes.iter().filter(|s| s.1 * 3 >= n || s.1 > 12).map(|s| s.0).fold(0.0, f64::max);
        let size = if size > 0.0 { size } else { sizes.iter().max_by_key(|s| s.1).map_or(10.0, |s| s.0) };
        let y = letters.iter().filter(|l| (l.size - size).abs() < 0.3).map(|l| l.y).next().unwrap_or(letters[0].y);
        Seg { x0: letters[0].x0, x1: letters.iter().map(|l| l.x1).fold(f64::MIN, f64::max), y, size, letters }
    }
    pub fn text(&self) -> String {
        self.letters.iter().map(|l| l.text.as_str()).collect()
    }
}

/// Everything that stands on one row of a column.
#[derive(Clone, Debug)]
pub struct Line {
    pub segs: Vec<Seg>,
    pub y: f64,
    pub x0: f64,
    pub x1: f64,
    pub size: f64,
}

impl Line {
    fn new(segs: Vec<Seg>) -> Line {
        let size = segs.iter().map(|s| s.size).fold(0.0, f64::max);
        let y = segs.iter().max_by(|a, b| a.size.total_cmp(&b.size)).map_or(0.0, |s| s.y);
        Line { x0: segs[0].x0, x1: segs.iter().map(|s| s.x1).fold(f64::MIN, f64::max), y, size, segs }
    }
    pub fn r(&self) -> Rect {
        Rect::new(self.x0, self.y - 0.8 * self.size, self.x1, self.y + 0.22 * self.size)
    }
    fn text(&self) -> String {
        self.segs.iter().map(|s| s.text()).collect::<Vec<_>>().join("\t")
    }
    /// Size of the highest letters.
    fn tall(&self) -> f64 {
        self.segs.iter().flat_map(|s| &s.letters).filter(|l| l.text != " ").map(|l| l.size).fold(self.size, f64::max)
    }
    fn first_word(&self) -> f64 {
        let l = &self.segs[0].letters;
        let n = l.iter().position(|c| c.text == " ").unwrap_or(l.len());
        l[n.max(1) - 1].x1 - l[0].x0
    }
}

fn plain(s: &str) -> String {
    s.chars()
        .map(|c| match c {
            'ﬀ' => "ff".to_string(),
            'ﬁ' => "fi".to_string(),
            'ﬂ' => "fl".to_string(),
            'ﬃ' => "ffi".to_string(),
            'ﬄ' => "ffl".to_string(),
            '\u{f0b7}' => "•".to_string(),
            '\u{f0a7}' => "▪".to_string(),
            '\u{a0}' => " ".to_string(),
            c => c.to_string(),
        })
        .collect()
}

pub fn rows(letters: &[Letter]) -> Vec<Vec<Seg>> {
    let blanks: Vec<&Letter> = letters.iter().filter(|l| l.text.trim().is_empty()).collect();
    // Files that draw their spaces: the gaps need not tell them.
    let told = blanks.len() * 12 > letters.len();
    let mut v: Vec<Letter> = letters.iter().filter(|l| !l.text.trim().is_empty()).cloned().collect();
    v.sort_by(|a, b| a.y.total_cmp(&b.y).then(a.x0.total_cmp(&b.x0)));
    let mut rows: Vec<(Vec<Letter>, f64, f64)> = Vec::new();
    for c in v {
        let hit = rows.iter_mut().rev().take(8).find(|(r, y, size)| {
            let d = (c.y - y).abs();
            if d < 0.12 * c.size.min(*size) {
                return true;
            }
            let near = || r.iter().any(|o| (c.x0 - o.x1).abs() < 0.4 * o.size.max(c.size) || (o.x0 - c.x1).abs() < 0.4 * o.size.max(c.size));
            let small = c.size.min(*size) < 0.85 * c.size.max(*size);
            (small && d < 0.55 * c.size.max(*size) && near() && !r.iter().any(|o| c.x1.min(o.x1) - c.x0.max(o.x0) > 0.4 * (c.x1 - c.x0))) || (d < 0.3 * c.size.min(*size) && near())
        });
        match hit {
            Some(r) => {
                if c.size > r.2 * 1.05 {
                    r.1 = c.y;
                    r.2 = c.size;
                }
                r.0.push(c);
            }
            None => {
                let (y, s) = (c.y, c.size);
                rows.push((vec![c], y, s));
            }
        }
    }
    // Small raised letters met before the row they belong to.
    for i in 0..rows.len() {
        for j in i.saturating_sub(4)..(i + 5).min(rows.len()) {
            let (a, b) = (&rows[i], &rows[j]);
            if i == j || a.0.is_empty() || b.0.is_empty() || a.2 > 0.85 * b.2 || (a.1 - b.1).abs() > 0.62 * b.2 {
                continue;
            }
            let near = |c: &Letter| b.0.iter().any(|o| (c.x0 - o.x1).abs() < 0.45 * o.size || (o.x0 - c.x1).abs() < 0.45 * o.size);
            if a.0.iter().any(|c| b.0.iter().any(|o| c.x1.min(o.x1) - c.x0.max(o.x0) > 0.4 * (c.x1 - c.x0))) {
                continue;
            }
            // Every group of letters touches a letter of the row.
            let mut v: Vec<&Letter> = a.0.iter().collect();
            v.sort_by(|a, b| a.x0.total_cmp(&b.x0));
            let ok = v.chunk_by(|p, q| q.x0 - p.x1 < 0.6 * p.size).all(|g| near(g[0]) || near(g[g.len() - 1]));
            if ok {
                let list = std::mem::take(&mut rows[i].0);
                rows[j].0.extend(list);
                break;
            }
        }
    }
    rows.retain(|r| !r.0.is_empty());
    let mut out = Vec::new();
    for (mut row, y, size) in rows {
        row.sort_by(|a, b| a.x0.total_cmp(&b.x0).then(a.op.cmp(&b.op)));
        row.dedup_by(|a, b| a.text == b.text && (a.x0 - b.x0).abs() < 0.12 * a.size && (a.y - b.y).abs() < 0.12 * a.size);
        let mut gaps: Vec<f64> = row.windows(2).map(|w| (w[1].x0 - w[0].x1) / w[1].size.max(w[0].size)).filter(|g| *g > 0.16).collect();
        gaps.sort_by(f64::total_cmp);
        let usual = gaps.get(gaps.len() / 4).copied().unwrap_or(0.0);
        let far = if gaps.len() >= 3 { (2.1 * usual).clamp(0.75, 1.9) } else { 0.85 };
        let mine: Vec<&&Letter> = blanks.iter().filter(|b| (b.y - y).abs() < 0.3 * size).collect();
        let mut segs = Vec::new();
        let mut cur: Vec<Letter> = Vec::new();
        for c in row {
            if let Some(l) = cur.last() {
                let size = l.size.max(c.size);
                let gap = c.x0 - l.x1;
                let drawn = || mine.iter().any(|b| b.x0 > l.x0 + 0.01 && b.x0 < c.x0 - 0.01 && b.x1 > l.x1 - 0.1 * size);
                if gap > far * size {
                    segs.push(Seg::new(std::mem::take(&mut cur)));
                } else if gap > if told { 0.33 } else { 0.16 } * size || (gap > -0.1 * size && drawn()) {
                    let like = if l.size < c.size { &c } else { l };
                    let s = Letter { text: " ".into(), x0: l.x1, x1: c.x0, ..like.clone() };
                    cur.push(s);
                }
            }
            cur.push(c);
        }
        if !cur.is_empty() {
            segs.push(Seg::new(cur));
        }
        out.push(segs);
    }
    out.sort_by(|a, b| a[0].y.total_cmp(&b[0].y));
    out
}

/// Visual order to reading order.
fn logical(v: &[Letter]) -> Vec<Letter> {
    let s: String = v.iter().map(|c| c.text.as_str()).collect();
    let mut v = v.to_vec();
    if !s.chars().any(is_rtl) {
        return v;
    }
    let rtl = |c: &Letter| c.text.chars().any(is_rtl);
    let ltr = |c: &Letter| c.text.chars().any(|c| (c.is_alphabetic() && !is_rtl(c)) || c.is_numeric());
    let whole = mostly_rtl(&s);
    if whole {
        v.reverse();
    }
    let turn = |c: &Letter| if whole { ltr(c) } else { rtl(c) };
    let mut i = 0;
    while i < v.len() {
        if turn(&v[i]) {
            let mut j = i;
            while j + 1 < v.len() && (turn(&v[j + 1]) || (!ltr(&v[j + 1]) && !rtl(&v[j + 1]) && v[j + 1..].iter().find(|c| ltr(c) || rtl(c)).is_some_and(turn))) {
                j += 1;
            }
            v[i..=j].reverse();
            i = j;
        }
        i += 1;
    }
    if whole {
        for c in &mut v {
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
    }
    v
}

// ---------------------------------------------------------------------------------------------
// Paragraphs

/// Marks laid on the letters: underlines, strikes, coloured backgrounds, links.
#[derive(Default, Clone)]
pub struct Marks {
    pub under: Vec<(Rect, [u8; 3])>,
    pub strike: Vec<Rect>,
    pub shade: Vec<(Rect, [u8; 3])>,
    pub links: Vec<(Rect, Arc<str>)>,
}

pub struct Maker<'a> {
    pub fonts: &'a mut Fonts,
    pub families: &'a [(Rc<str>, bool)],
    pub infos: &'a [FontInfo],
    pub marks: Marks,
    /// The usual distance between lines, for a size of 1.
    pub usual: f64,
    /// Every distance that comes back on the page.
    pub steps: Vec<f64>,
    pub body: f64,
    /// Numbers equal to this one are the number of the page.
    pub number: Option<i64>,
}

/// The mark in front of an item: what it says, and how many letters it takes.
fn mark(l: &Line) -> Option<(String, usize, f64)> {
    let first = &l.segs[0].letters;
    let n = first.iter().position(|c| c.text == " ").unwrap_or(first.len());
    let word: String = first[..n].iter().map(|c| plain(&c.text)).collect();
    // Where the text of the item starts.
    let at = if n < first.len() { first.get(n + 1)?.x0 } else { l.segs.get(1)?.x0 };
    let one = word.chars().count() == 1 && word.chars().all(|c| "•◦▪‣●○■□–·-*➢✓❖➔►▶◆◇".contains(c));
    let stem = word.strip_suffix(['.', ')']).map(|s| s.strip_prefix('(').unwrap_or(s));
    let numbered = stem.is_some_and(|s| {
        !s.is_empty() && ((s.len() <= 3 && s.bytes().all(|b| b.is_ascii_digit())) || (s.len() == 1 && s.bytes().all(|b| b.is_ascii_alphabetic())) || (s.len() <= 5 && s.chars().all(|c| "ivxlc".contains(c))))
    });
    let near = at - l.x0 < 5.0 * l.size.max(8.0);
    ((one || numbered) && near).then_some((word, n, at))
}

fn same_look(a: &Letter, b: &Letter) -> bool {
    a.font == b.font && a.color == b.color
}

struct Group {
    lines: Vec<Line>,
    /// Start of the text when a mark comes first.
    hang: Option<f64>,
    centered: bool,
}

fn spread(v: impl Iterator<Item = f64>) -> f64 {
    let (a, b) = v.fold((f64::MAX, f64::MIN), |(a, b), x| (a.min(x), b.max(x)));
    if a > b { 0.0 } else { b - a }
}

impl Maker<'_> {
    fn whole_look(&self, l: &Line) -> (bool, bool) {
        let mut it = l.segs.iter().flat_map(|s| &s.letters).filter(|c| c.text != " ");
        let bold = it.clone().all(|c| self.infos[c.font].bold);
        (bold, it.all(|c| self.infos[c.font].italic))
    }

    fn group(&self, lines: Vec<Line>, col: (f64, f64)) -> Vec<Group> {
        let mut out: Vec<Group> = Vec::new();
        let width = col.1 - col.0;
        let middle = |l: &Line| (l.x0 + l.x1) / 2.0;
        let is_centered = |l: &Line| {
            let (a, b) = (l.x0 - col.0, col.1 - l.x1);
            l.segs.len() == 1 && a > 0.04 * width && (a - b).abs() < 0.012 * width + 1.0
        };
        // Where the lines of this column were broken: the place that explains most of them.
        let pairs: Vec<(f64, f64)> = lines
            .windows(2)
            .filter(|w| {
                let step = w[1].y - w[0].y;
                w[0].segs.len() == 1 && w[1].segs.len() == 1 && (w[0].size - w[1].size).abs() < 0.3 && step > 0.0 && step < 2.6 * w[1].size && !is_centered(&w[0])
            })
            .map(|w| (w[0].x1, w[0].x1 + w[1].first_word() + 0.25 * w[1].size))
            .collect();
        let limit = pairs
            .iter()
            .map(|p| (pairs.iter().filter(|q| q.0 <= p.0 + 0.8 && p.0 + 0.8 < q.1).count(), p.0))
            .max_by(|a, b| a.0.cmp(&b.0).then(a.1.total_cmp(&b.1)))
            .filter(|b| b.0 >= 3 && b.0 * 4 >= pairs.len() && b.1 > col.0 + 0.55 * width)
            .map(|b| b.1 + 0.8);
        // Right edge of the lines around, when they stop before the edge of the column.
        let edges: Vec<f64> = (0..lines.len())
            .map(|i| {
                let l = &lines[i];
                let like = |a: &Line, b: &Line| {
                    let p = b.y - a.y;
                    a.segs.len() == 1 && b.segs.len() == 1 && (a.size - b.size).abs() < 0.3 && p > 0.0 && (p < 1.25 * self.usual * a.size.max(b.size) || self.steps.iter().any(|s| (s - p / b.size).abs() < 0.03)) && (a.x0 - b.x0).abs() < 4.0 * a.size
                };
                let mut a = i;
                while a > 0 && like(&lines[a - 1], &lines[a]) {
                    a -= 1;
                }
                let mut b = i;
                while b + 1 < lines.len() && like(&lines[b], &lines[b + 1]) {
                    b += 1;
                }
                let run = &lines[a..=b];
                let r = run.iter().map(|l| l.x1).fold(f64::MIN, f64::max);
                let full = run.windows(2).filter(|w| r - w[0].x1 < w[1].first_word() + 0.3 * l.size).count();
                if run.len() >= 4 && full * 4 >= (run.len() - 1) * 3 {
                    r
                } else {
                    limit.filter(|e| r <= *e).unwrap_or(col.1.max(r))
                }
            })
            .collect();
        let starts: Vec<(f64, f64)> = lines.iter().map(|l| (l.x0, l.y)).collect();
        for (i, l) in lines.into_iter().enumerate() {
            let m = mark(&l);
            let join = out.last().is_some_and(|g| {
                let p = g.lines.last().unwrap();
                if l.segs.len() > 1 || m.is_some() {
                    return false;
                }
                // A term and its explanation, that goes on under itself.
                let label = g.lines.len() == 1 && p.segs.len() == 2 && (l.x0 - p.segs[1].x0).abs() < 0.12 * l.size + 0.3;
                if p.segs.len() > 1 && !label && !(g.lines.len() == 1 && p.segs.len() == 2 && g.hang.is_some()) {
                    return false;
                }
                let size = p.size.max(l.size);
                if (p.size - l.size).abs() > 0.05 * size {
                    return false;
                }
                // A larger word pushes its line down.
                let step = (l.y - p.y) * l.size / l.tall();
                if step < 0.5 * size {
                    return false;
                }
                let tol = 0.045 * size + 0.15;
                if g.lines.len() >= 2 {
                    let usual = g.lines.windows(2).map(|w| (w[1].y - w[0].y) * w[1].size / w[1].tall()).sum::<f64>() / (g.lines.len() - 1) as f64;
                    if (step - usual).abs() > tol.max(0.06 * usual) + 0.45 * (l.tall() - l.size + p.tall() - p.size) {
                        return false;
                    }
                } else if step > 1.12 * self.usual * size && (l.y - p.y > 1.2 * self.usual * l.tall().max(p.tall()) || l.tall().max(p.tall()) < 1.1 * size) && !self.steps.iter().any(|s| (s - step / size).abs() < 0.03) {
                    // Wider lines than usual: the next one keeps the same distance.
                    let same = starts.get(i + 1).is_some_and(|n| (n.1 - l.y - step).abs() < tol && (n.0 - l.x0).abs() < 1.0);
                    if !same || step > 2.6 * size {
                        return false;
                    }
                }
                let (a, b) = (self.whole_look(p), self.whole_look(&l));
                if a != b && (a.0 != b.0) && g.lines.len() == 1 && (a.0 || b.0) {
                    // A bold title above its text.
                    let pure = |l: &Line| self.whole_look(l).0;
                    if pure(p) != pure(&l) && (p.segs[0].letters.iter().all(|c| self.infos[c.font].bold) || !p.segs[0].letters.iter().any(|c| self.infos[c.font].bold)) {
                        return false;
                    }
                }
                let word = l.first_word();
                let room = if g.centered { width - (p.x1 - p.x0) } else { edges[i - 1] - p.x1 };
                if room > word + 0.35 * size {
                    return false;
                }
                let near = |a: f64, b: f64| (a - b).abs() < 0.12 * size + 0.3;
                if label {
                    return true;
                }
                // Lines set to the right or to the middle, however long.
                if g.hang.is_none() && !near(l.x0, p.x0) && ((l.x1 - p.x1).abs() < 0.6 || (middle(&l) - middle(p)).abs() < 0.5) {
                    return true;
                }
                if let Some(h) = g.hang {
                    return near(l.x0, h) || (g.lines.len() > 1 && near(l.x0, g.lines[1].x0));
                }
                if g.lines.len() >= 2 {
                    near(l.x0, g.lines[1].x0) || (g.centered && near(middle(&l), middle(p))) || (near(l.x1, p.x1) && near(g.lines[0].x1, g.lines[1].x1) && !near(g.lines[0].x0, g.lines[1].x0) && l.x0 > col.0 + 0.3 * width)
                } else if l.x0 > p.x0 && !g.centered && l.x0 - p.x0 < 4.0 * size {
                    // The first line sticks out: the next one tells.
                    near(l.x0, p.x0) || starts.get(i + 1).is_none_or(|n| near(n.0, l.x0) || n.1 - l.y > 1.25 * step)
                } else {
                    near(l.x0, p.x0) || (l.x0 < p.x0 && p.x0 - l.x0 < 6.0 * size && !g.centered) || (g.centered && near(middle(&l), middle(p))) || (near(l.x1, p.x1) && l.x0 > col.0 + 0.3 * width)
                }
            });
            if join {
                let g = out.last_mut().unwrap();
                let p = &g.lines[g.lines.len() - 1];
                if g.lines.len() == 1 && (l.x0 - p.x0).abs() > 1.0 && (middle(&l) - middle(p)).abs() < 0.5 {
                    g.centered = true;
                }
                g.lines.push(l);
            } else {
                let beside = |j: Option<usize>| j.and_then(|j| starts.get(j)).is_some_and(|s| (s.0 - l.x0).abs() < 0.6 && (s.1 - l.y).abs() < 2.5 * l.size);
                let centered = is_centered(&l) && !beside(i.checked_sub(1)) && !beside(Some(i + 1));
                out.push(Group { hang: m.map(|m| m.2), centered, lines: vec![l] });
            }
        }
        out
    }

    /// The runs of a line; `skip` letters go away.
    fn runs(&mut self, l: &Line, seg: usize, skip: usize) -> Vec<(String, Look, f64, usize)> {
        let s = &l.segs[seg];
        let list = logical(&s.letters[skip.min(s.letters.len())..]);
        let mut out: Vec<(String, Look, f64, usize)> = Vec::new();
        let mut style: Option<(Letter, Look)> = None;
        for c in &list {
            if c.text == " " {
                if let Some(o) = out.last_mut() {
                    o.0.push(' ');
                    let mid = Point::new((c.x0 + c.x1) / 2.0, c.y - 0.3 * c.size);
                    let keep = (!o.1.under || self.marks.under.iter().any(|u| u.0.contains(mid))) && (o.1.shade.is_none() || self.marks.shade.iter().any(|u| u.0.contains(mid)));
                    if !keep {
                        // The mark stops before the space.
                        o.0.pop();
                        let look = Look { under: false, shade: None, link: None, ..o.1.clone() };
                        out.push((" ".into(), look, c.size, c.font));
                    }
                }
                continue;
            }
            let mid = Point::new((c.x0 + c.x1) / 2.0, c.y - 0.3 * c.size);
            let small = c.size < 0.85 * l.size;
            let shift = if small && c.y < s.y - 0.12 * l.size {
                1
            } else if small && c.y > s.y + 0.05 * l.size {
                2
            } else {
                0
            };
            let size = if shift > 0 {
                // The size of the letters next to it.
                let beside = s.letters.iter().filter(|o| o.size > c.size * 1.15 && o.text != " ").min_by(|a, b| (a.x0 - c.x0).abs().total_cmp(&(b.x0 - c.x0).abs())).map_or(l.size, |o| o.size);
                beside.min(c.size / 0.55)
            } else {
                c.size
            };
            let look = Look {
                family: self.families[c.font].0.clone(),
                bold: self.infos[c.font].bold,
                italic: self.infos[c.font].italic,
                size: (size * 2.0).round().max(2.0) as u32,
                color: c.color,
                under: self.marks.under.iter().any(|u| u.0.contains(mid)),
                strike: self.marks.strike.iter().any(|u| u.contains(mid)),
                shift,
                shade: self.marks.shade.iter().find(|u| u.0.contains(mid)).map(|u| u.1),
                link: self.marks.links.iter().find(|u| u.0.contains(mid)).map(|u| u.1.clone()),
                scale: 100,
                spacing: 0,
            };
            let text = plain(&c.text);
            match (out.last_mut(), &style) {
                (Some(o), Some((p, k))) if *k == look && same_look(p, c) && o.1 == look => o.0.push_str(&text),
                _ => out.push((text, look.clone(), c.size, c.font)),
            }
            style = Some((c.clone(), look));
        }
        out
    }

    fn width(&mut self, text: &str, look: &Look, size: f64) -> f64 {
        let face = self.fonts.face(&look.family, look.bold, look.italic);
        let mut w = 0.0;
        for c in text.chars() {
            let f = self.fonts.for_char(face, c, look.bold, look.italic);
            w += self.fonts.simple(f, c).map_or(0.5, |g| g.1 as f64);
        }
        w * size
    }

    /// Height above and below the base line.
    pub fn height(&mut self, look: &Look) -> (f64, f64) {
        let f = self.fonts.face(&look.family, look.bold, look.italic);
        let k = look.size as f64 / 2.0;
        (self.fonts.faces[f].up as f64 * k, self.fonts.faces[f].down as f64 * k)
    }

    fn known(&self, look: &Look) -> bool {
        self.families.iter().any(|f| f.0 == look.family && f.1)
    }

    /// Paragraphs for the lines of a column, from the height `cursor` down.
    pub fn paras(&mut self, mut lines: Vec<Line>, col: (f64, f64), cursor: &mut f64) -> Vec<Block> {
        // Few words stretched over a narrow column are one piece, not two.
        let edge = lines.iter().map(|l| l.x1).fold(f64::MIN, f64::max);
        for i in 0..lines.len() {
            let l = &lines[i];
            if l.segs.len() < 2 || (l.x1 - edge).abs() > 1.0 {
                continue;
            }
            let mut gaps: Vec<f64> = l.segs.windows(2).map(|w| w[1].x0 - w[0].x1).collect();
            gaps.extend(l.segs.iter().flat_map(|s| &s.letters).filter(|c| c.text == " ").map(|c| c.x1 - c.x0));
            let (a, b) = gaps.iter().fold((f64::MAX, 0f64), |(a, b), g| (a.min(*g), b.max(*g)));
            let like = |j: Option<usize>| j.and_then(|j| lines.get(j)).is_some_and(|o| o.segs.len() == 1 && (o.x0 - l.x0).abs() < 1.0 && (o.y - l.y).abs() < 1.8 * l.size);
            if b > 1.25 * a || b > 3.0 * l.size || !(like(i.checked_sub(1)) || like(Some(i + 1))) {
                continue;
            }
            let mut all: Vec<Letter> = Vec::new();
            for s in &l.segs {
                if let Some(p) = all.last() {
                    all.push(Letter { text: " ".into(), x0: p.x1, x1: s.x0, ..p.clone() });
                }
                all.extend(s.letters.iter().cloned());
            }
            lines[i] = Line::new(vec![Seg::new(all)]);
        }
        let groups = self.group(lines, col);
        groups.into_iter().map(|g| Block::Para(self.para(g, col, cursor))).collect()
    }

    fn para(&mut self, g: Group, col: (f64, f64), cursor: &mut f64) -> Para {
        let n = g.lines.len();
        let width = col.1 - col.0;
        let all: String = g.lines.iter().map(Line::text).collect();
        let rtl = mostly_rtl(&all);
        let m = g.hang.and_then(|_| mark(&g.lines[0])).filter(|_| !rtl);
        let tol = 0.9;
        let lines = &g.lines;
        // Alignment.
        let single = lines.iter().skip(1).all(|l| l.segs.len() == 1) && (lines[0].segs.len() == 1 || (lines[0].segs.len() == 2 && (m.is_some() || n > 1)));
        let lefts = spread(lines.iter().skip(1).map(|l| l.x0));
        let rights = spread(lines.iter().take(n - 1).map(|l| l.x1));
        let middles = spread(lines.iter().map(|l| (l.x0 + l.x1) / 2.0));
        let ends = spread(lines.iter().map(|l| l.x1));
        let align = if !single {
            Align::Left
        } else if n == 1 {
            let l = &lines[0];
            if m.is_some() {
                Align::Left
            } else if g.centered {
                Align::Center
            } else if (col.1 - l.x1).abs() < 1.0 && l.x0 > col.0 + 0.35 * width {
                Align::Right
            } else {
                Align::Left
            }
        } else if g.centered && middles < 1.6 && (ends > tol || n == 2 && lines[1].x1 < lines[0].x1 - tol) && spread(lines.iter().map(|l| l.x0)) > tol {
            Align::Center
        } else if lefts < tol && rights < tol && (n > 2 || lines[0].x1 - lines[1].x1 > -tol) && self.stretched(lines, m.as_ref().map(|m| m.1)) {
            Align::Both
        } else if ends < tol && spread(lines.iter().map(|l| l.x0)) > tol && (lefts > tol || lines[1].x0 > col.0 + 0.3 * width) {
            Align::Right
        } else {
            Align::Left
        };

        // Runs, line by line, with the width they have in the file and in our font.
        let skip = m.as_ref().map(|(_, k, _)| *k);
        type Runs = Vec<(String, Look, f64, usize)>;
        let mut runs: Vec<Vec<Runs>> = Vec::new();
        for (i, l) in g.lines.iter().enumerate() {
            let mut segs = Vec::new();
            for s in 0..l.segs.len() {
                let mut k = 0;
                if i == 0 && s == 0 && let Some(n) = skip {
                    // The mark goes to the list.
                    k = (n + 1).min(l.segs[0].letters.len());
                    if n >= l.segs[0].letters.len() {
                        continue;
                    }
                }
                segs.push(self.runs(l, s, k));
            }
            runs.push(segs);
        }
        // Fit our fonts to the widths of the original.
        let both = align == Align::Both;
        let (mut wide, mut count) = (0.0, 0);
        for l in &g.lines {
            let blank = self.space(l).max(0.1);
            for c in l.segs.iter().flat_map(|s| &s.letters).filter(|c| c.text == " ") {
                wide += (c.x1 - c.x0) / blank;
                count += 1;
            }
        }
        let odd = count > 0 && !(0.5..1.8).contains(&(wide / count as f64));
        let mut fit: HashMap<(usize, u32), (f64, f64, usize, f64)> = HashMap::new();
        for (i, l) in g.lines.iter().enumerate() {
            for (s, seg) in l.segs.iter().enumerate() {
                let start = if i == 0 && s == 0 { skip.map_or(0, |n| (n + 1).min(seg.letters.len())) } else { 0 };
                let mut a = start;
                while a < seg.letters.len() {
                    let first = &seg.letters[a];
                    let mut b = a + 1;
                    while b < seg.letters.len() && seg.letters[b].font == first.font && (seg.letters[b].size - first.size).abs() < 0.05 && !((both || rtl || odd) && seg.letters[b].text == " ") {
                        b += 1;
                    }
                    while b > a + 1 && seg.letters[b - 1].text == " " {
                        b -= 1;
                    }
                    if first.text != " " {
                        let text: String = seg.letters[a..b].iter().map(|c| c.text.as_str()).collect();
                        let look = Look { family: self.families[first.font].0.clone(), bold: self.infos[first.font].bold, italic: self.infos[first.font].italic, ..Default::default() };
                        let nat = self.width(&plain(&text), &look, (first.size * 2.0).round() / 2.0);
                        let act = seg.letters[b - 1].x1 - first.x0;
                        let e = fit.entry((first.font, (first.size * 2.0).round() as u32)).or_default();
                        e.0 += act;
                        e.1 += nat;
                        e.2 += text.chars().count().saturating_sub(1);
                        e.3 += seg.letters[a..b].windows(2).filter(|w| w[0].text != " " && w[1].text != " ").map(|w| w[1].x0 - w[0].x1).sum::<f64>();
                    }
                    a = b;
                }
            }
        }
        let shape: HashMap<(usize, u32), (u32, i32)> = fit
            .into_iter()
            .map(|(k, (act, nat, n, apart))| {
                let size = k.1 as f64 / 2.0;
                let r = act / nat.max(0.1);
                if n < 2 || (r - 1.0).abs() < 0.0035 || !(0.4..2.5).contains(&r) || (act - nat).abs() < 0.25 {
                    return (k, (100, 0));
                }
                let step = (act - nat) / n as f64;
                if step.abs() < 0.03 * size {
                    return (k, (100, (step * 20.0).round() as i32));
                }
                // Letters set apart keep their shape; wider letters are stretched.
                let apart = if apart / n as f64 > 0.03 * size { apart } else { 0.0 };
                let p = ((act - apart) / nat * 100.0).round().clamp(50.0, 200.0);
                if (p - 100.0).abs() < 3.0 {
                    return (k, (100, (step * 20.0).round() as i32));
                }
                (k, (p as u32, ((act - nat * p / 100.0) / n as f64 * 20.0).round() as i32))
            })
            .collect();
        for (i, line) in runs.iter_mut().enumerate() {
            let gone = g.lines[i].segs.len() - line.len();
            for (j, seg) in line.iter_mut().enumerate() {
                for r in seg.iter_mut() {
                    if r.1.shift == 0 && let Some((p, s)) = shape.get(&(r.3, (r.2 * 2.0).round() as u32)) {
                        r.1.scale = *p;
                        r.1.spacing = *s;
                    }
                }
                // Another font never has all the same widths: each line gets its own correction.
                if both || rtl || (i == 0 && j == 0 && skip.is_some()) {
                    continue;
                }
                let s = &g.lines[i].segs[j + gone];
                let (mut have, mut n) = (0.0, 0);
                for r in seg.iter() {
                    let k = r.0.chars().count();
                    let size = if r.1.shift > 0 { r.2 } else { r.1.size as f64 / 2.0 };
                    have += self.width(&r.0, &r.1, size) * r.1.scale as f64 / 100.0 + k as f64 * r.1.spacing as f64 / 20.0;
                    n += k;
                }
                let dots = seg.iter().map(|r| r.0.matches('.').count() + 3 * r.0.matches('…').count()).sum::<usize>();
                if dots > 5 {
                    continue;
                }
                let more = s.x1 - s.x0 - have;
                if n > 3 && more.abs() > 1.2 && more.abs() < 0.3 * have {
                    let step = (more / n as f64 * 20.0).round() as i32;
                    seg.iter_mut().for_each(|r| r.1.spacing += step);
                }
            }
        }

        // Where the text starts and stops.
        let text0 = m.as_ref().map(|m| m.2);
        let first_x = g.lines[0].x0;
        let body_x = if n > 1 { g.lines[1..].iter().map(|l| l.x0).fold(f64::MAX, f64::min) } else { text0.unwrap_or(first_x) };
        let mut left = body_x - col.0;
        let mut first = first_x - body_x;
        let line_end = g.lines.iter().map(|l| l.x1).fold(f64::MIN, f64::max);
        // Between which widths do the lines break at the same words?
        let mut low: f64 = 0.0;
        let mut high = f64::MAX;
        let mut spans = Vec::new();
        for (i, l) in g.lines.iter().enumerate() {
            let words: Vec<&[Letter]> = l.segs.iter().flat_map(|s| s.letters.split(|c| c.text == " ")).filter(|w| !w.is_empty()).collect();
            let used: f64 = words.iter().map(|w| w[w.len() - 1].x1 - w[0].x0).sum();
            let blank = self.space(l);
            let start = if i == 0 { first } else { 0.0 };
            let w = if both { start + used + blank * (words.len() - 1) as f64 } else { start + l.x1 - l.x0 };
            low = low.max(w);
            if i + 1 < n {
                let h = w + blank + g.lines[i + 1].first_word();
                high = high.min(h);
                // Word squeezes the spaces of a justified line to take one more word.
                spans.push(if both { h - 0.2 * blank * words.len() as f64 } else { h });
            }
        }
        let full = col.1 - body_x;
        let mut breaks = vec![false; n];
        let mut right = 0.0;
        match align {
            Align::Both => {
                let w = g.lines[..n - 1].iter().map(|l| l.x1).sum::<f64>() / (n - 1).max(1) as f64 - body_x;
                right = full - w;
                if right.abs() < 0.3 {
                    right = 0.0;
                }
                for (i, h) in spans.iter().enumerate() {
                    breaks[i] = *h <= w + 0.4;
                }
            }
            Align::Left if !rtl => {
                let slack = 1.6;
                if n > 1 {
                    let w = if full > low + slack && full < high - slack {
                        full
                    } else if low + 2.0 * slack < high {
                        if full >= high { (high - 3.0).max((low + high) / 2.0) } else { (low + 3.0).min((low + high) / 2.0) }
                    } else {
                        full.max(low + 1.0)
                    };
                    right = full - w;
                    for (i, h) in spans.iter().enumerate() {
                        breaks[i] = *h <= w + 1.0;
                    }
                } else if low > full - 1.5 && single {
                    right = full - low - 4.0;
                }
            }
            Align::Center => {
                left = 0.0;
                first = 0.0;
                let mid = g.lines.iter().map(|l| (l.x0 + l.x1) / 2.0).sum::<f64>() / n as f64;
                let off = 2.0 * mid - col.0 - col.1;
                if off > 0.4 {
                    left = off;
                } else if off < -0.4 {
                    right = -off;
                }
                let w = width - left.max(0.0) - right.max(0.0);
                let widest = g.lines.iter().map(|l| l.x1 - l.x0).fold(0.0, f64::max);
                if w < widest + 1.0 {
                    let more = (widest + 2.0 - w) / 2.0;
                    left -= more;
                    right -= more;
                }
                for i in 0..n - 1 {
                    breaks[i] = g.lines[i].x1 - g.lines[i].x0 + self.space(&g.lines[i]) + g.lines[i + 1].first_word() <= w.max(widest + 2.0) + 0.2;
                }
            }
            Align::Right => {
                left = 0.0;
                first = 0.0;
                right = col.1 - line_end;
                let widest = g.lines.iter().map(|l| l.x1 - l.x0).fold(0.0, f64::max);
                if width - right < widest + 1.0 {
                    left = width - right - widest - 2.0;
                }
                breaks[..n - 1].fill(true);
            }
            Align::Left => {}
        }
        let mut geom = align;
        if rtl {
            // Everything is measured from the right.
            let start = g.lines.iter().skip(usize::from(n > 1)).map(|l| l.x1).fold(f64::MIN, f64::max);
            left = col.1 - start;
            first = if n > 1 { start - g.lines[0].x1 } else { 0.0 };
            right = 0.0;
            geom = match align {
                Align::Center => Align::Center,
                Align::Both => Align::Both,
                _ => Align::Left,
            };
            if align == Align::Center {
                left = 0.0;
                first = 0.0;
            }
            breaks[..n - 1].fill(true);
        }
        if right.abs() < 0.05 {
            right = 0.0;
        }
        if left.abs() < 0.05 {
            left = 0.0;
        }
        if first.abs() < 0.3 {
            first = 0.0;
        }

        // Tabs between the pieces of a row.
        let mut stops = Vec::new();
        let mut pieces: Vec<Piece> = Vec::new();
        let number = self.number;
        let heights: Vec<Vec<Look>> = runs.iter().map(|segs| segs.iter().flatten().filter(|r| r.1.shift == 0).map(|r| r.1.clone()).collect()).collect();
        for (i, segs) in runs.into_iter().enumerate() {
            let shifted = usize::from(i == 0 && skip.is_some_and(|n| n >= g.lines[0].segs[0].letters.len()));
            for (s, mut list) in segs.into_iter().enumerate() {
                if s > 0 {
                    let seg = &g.lines[i].segs[s + shifted];
                    let last = s + shifted + 1 == g.lines[i].segs.len();
                    let ends = last && (seg.x1 - col.1).abs() < 1.5 && !rtl;
                    // Dots in between become the leader of the tab.
                    let mut dots = false;
                    for t in [pieces.last_mut().and_then(|p| if let Piece::Text(t, _) = p { Some(t) } else { None }), None].into_iter().flatten() {
                        let k = t.trim_end().trim_end_matches(['.', ' ', '…']).len();
                        if t[k..].matches('.').count() + 3 * t[k..].matches('…').count() >= 5 {
                            t.truncate(k);
                            dots = true;
                        }
                    }
                    pieces.push(Piece::Tab);
                    let from = |x: f64| if rtl { col.1 - x } else { x - col.0 };
                    stops.push(if ends { Stop { at: seg.x1 - col.0, right: true, dots } } else { Stop { at: from(if rtl { seg.x1 } else { seg.x0 }), right: false, dots } });
                } else if s == 0 && !rtl && let Some((t, end)) = leader(&mut list, &g.lines[i], col) {
                    // "Title ........ 12" in one piece.
                    for r in list.drain(..) {
                        push(&mut pieces, r.0, r.1, None);
                    }
                    pieces.push(Piece::Tab);
                    stops.push(Stop { at: end - col.0, right: true, dots: true });
                    for r in t {
                        push(&mut pieces, r.0, r.1, None);
                    }
                    continue;
                }
                for r in list {
                    push(&mut pieces, r.0, r.1, number);
                }
            }
            if i + 1 < n {
                if breaks[i] {
                    pieces.push(Piece::Break);
                } else {
                    let l = &g.lines[i].segs.last().unwrap().letters;
                    let hyphen = l.last().is_some_and(|c| matches!(c.text.as_str(), "-" | "\u{ad}" | "‐"))
                        && l.len() > 2
                        && l[l.len() - 2].text.chars().all(char::is_lowercase)
                        && g.lines[i + 1].segs[0].letters[0].text.chars().next().is_some_and(char::is_lowercase);
                    if hyphen {
                        // The word goes on: a soft hyphen breaks at the same place.
                        if let Some(Piece::Text(t, _)) = pieces.last_mut() {
                            t.pop();
                            t.push('\u{ad}');
                        }
                    } else if let Some(Piece::Text(t, _)) = pieces.last_mut() {
                        t.push(' ');
                    }
                }
            }
        }

        // Heights of the font, line by line.
        let looks: Vec<Look> = pieces.iter().filter_map(|p| if let Piece::Text(_, l) | Piece::Page(l) = p { Some(l.clone()) } else { None }).collect();
        let main = looks.iter().max_by_key(|l| l.size).cloned().unwrap_or_else(|| Look { family: self.families.first().map_or_else(|| "Arial".into(), |f| f.0.clone()), size: 20, scale: 100, ..Default::default() });
        let tall: Vec<(f64, f64)> = heights
            .iter()
            .map(|v| {
                let mut m = (0f64, 0f64);
                for l in v {
                    let (a, b) = self.height(l);
                    m = (m.0.max(a), m.1.max(b));
                }
                if m.0 == 0.0 { self.height(&main) } else { m }
            })
            .collect();
        let known = looks.iter().all(|l| self.known(l));
        let (y0, y1) = (g.lines[0].y, g.lines[n - 1].y);
        let (up, h) = (tall[0].0, tall[0].0 + tall[0].1);
        let down = tall[n - 1].1;
        let mut pitch = Pitch::Exact(12.0);
        let (mut top, mut bottom) = (0.0, 0.0);
        let mut done = false;
        if known {
            if n > 1 {
                // Lines wider than their font leave the room under the text.
                let all: f64 = tall[..n - 1].iter().map(|t| t.0 + t.1).sum();
                let k = (y1 - tall[n - 1].0 - y0 + tall[0].0) / all;
                if k >= 0.999 {
                    pitch = Pitch::Times(k);
                    top = y0 - up;
                    bottom = y1 + down + (k - 1.0) * (tall[n - 1].0 + down);
                    done = true;
                } else {
                    let all: f64 = tall[1..].iter().map(|t| t.0 + t.1).sum();
                    let k = (y1 + down - y0 - tall[0].1) / all;
                    if k > 0.75 {
                        pitch = Pitch::Times(k);
                        top = y0 + tall[0].1 - k * h;
                        bottom = y1 + down;
                        done = true;
                    }
                }
            } else if y0 + down - *cursor > 0.75 * h {
                let room = y0 + down - *cursor;
                // Lines closer than their font wants.
                let k = if room < h - 0.05 && room > 0.75 * h { room / h } else { 1.0 };
                pitch = Pitch::Times(k);
                top = y0 + down - k * h;
                bottom = y0 + down;
                done = true;
            }
        }
        if !done {
            let size = main.size as f64 / 2.0;
            let p = if n > 1 { (y1 - y0) / (n - 1) as f64 } else { (1.2 * size).min(((y0 - *cursor) / 0.8).max(0.6 * size)) };
            pitch = Pitch::Exact(p);
            top = y0 - 0.8 * p;
            bottom = y1 + 0.2 * p;
        }
        let before = (top - *cursor).max(0.0);
        let before = (before * 20.0).round() / 20.0;
        let real = bottom - top;
        *cursor += before + real;
        let mark = m.map(|(t, _, _)| {
            let c = &g.lines[0].segs[0].letters[0];
            let look = Look { family: self.families[c.font].0.clone(), bold: self.infos[c.font].bold, italic: self.infos[c.font].italic, size: (c.size * 2.0).round() as u32, color: c.color, scale: 100, ..Default::default() };
            let symbol = self.infos[c.font].name.to_lowercase().contains("symbol");
            if t == "•" && (symbol || !own(&self.infos[c.font], &look.family)) { ("\u{f0b7}".to_string(), Look { family: "Symbol".into(), bold: false, italic: false, ..look }) } else { (t, look) }
        });
        let big = main.size as f64 / 2.0 / self.body;
        let bold = looks.iter().all(|l| l.bold);
        let chars = all.chars().count();
        let heading = if n <= 3 && chars < 160 && chars > 2 && mark.is_none() && stops.is_empty() && all.chars().any(char::is_alphabetic) {
            if big > 1.55 {
                1
            } else if big > 1.25 {
                2
            } else if big > 1.12 && bold {
                3
            } else {
                0
            }
        } else {
            0
        };
        Para { pieces, align: geom, left, right, first, stops, pitch, before, after: 0.0, rtl, mark, heading, end: main, floats: Vec::new(), tall: real }
    }

    fn space(&mut self, l: &Line) -> f64 {
        let c = &l.segs[0].letters[0];
        let look = Look { family: self.families[c.font].0.clone(), bold: self.infos[c.font].bold, italic: self.infos[c.font].italic, ..Default::default() };
        self.width(" ", &look, c.size)
    }

    /// Whether the spaces of the lines were stretched to reach the right edge.
    fn stretched(&mut self, lines: &[Line], skip: Option<usize>) -> bool {
        if lines.len() > 3 {
            return true;
        }
        let mut ratios = Vec::new();
        for (i, l) in lines[..lines.len() - 1].iter().enumerate() {
            let blank = self.space(l);
            let s = &l.segs[l.segs.len() - 1];
            let from = if i == 0 && l.segs.len() == 1 { skip.map_or(0, |s| s + 1) } else { 0 };
            ratios.extend(s.letters.iter().skip(from).filter(|c| c.text == " ").map(|c| (c.x1 - c.x0) / blank));
        }
        if ratios.is_empty() {
            return false;
        }
        let mean = ratios.iter().sum::<f64>() / ratios.len() as f64;
        lines.len() > 2 && mean > 1.02 || mean > 1.06
    }
}

/// Takes the number at the end of a line of dots.
#[allow(clippy::type_complexity)]
fn leader(list: &mut Vec<(String, Look, f64, usize)>, l: &Line, col: (f64, f64)) -> Option<(Vec<(String, Look, f64, usize)>, f64)> {
    if l.x1 < col.1 - 3.0 {
        return None;
    }
    let all: String = list.iter().map(|r| r.0.as_str()).collect();
    let body = all.trim_end_matches(|c: char| c.is_alphanumeric()).len();
    let title = all[..body].trim_end_matches(['.', ' ', '…']).len();
    let n = all[title..body].matches('.').count() + 3 * all[title..body].matches('…').count();
    if n < 5 || title == 0 || body == all.len() {
        return None;
    }
    let mut tail = Vec::new();
    let mut at = 0;
    let mut out = Vec::new();
    for r in list.drain(..) {
        let (a, b) = (at, at + r.0.len());
        at = b;
        if a < title {
            out.push((r.0[..title.min(b) - a].to_string(), r.1.clone(), r.2, r.3));
        }
        if b > body {
            tail.push((r.0[body.max(a) - a..].to_string(), r.1, r.2, r.3));
        }
    }
    *list = out;
    Some((tail, l.x1))
}

fn push(out: &mut Vec<Piece>, text: String, look: Look, number: Option<i64>) {
    if text.is_empty() {
        return;
    }
    if let Some(n) = number {
        // The number of the page, alone between other words.
        let n = n.to_string();
        let mut from = 0;
        while let Some(i) = text[from..].find(&n) {
            let i = i + from;
            let free = |c: Option<char>| c.is_none_or(|c| !c.is_alphanumeric());
            if free(text[..i].chars().next_back()) && free(text[i + n.len()..].chars().next()) {
                push(out, text[..i].to_string(), look.clone(), None);
                out.push(Piece::Page(look.clone()));
                push(out, text[i + n.len()..].to_string(), look, None);
                return;
            }
            from = i + n.len();
        }
    }
    if let Some(Piece::Text(t, l)) = out.last_mut()
        && *l == look
    {
        t.push_str(&text);
        return;
    }
    out.push(Piece::Text(text, look));
}

// ---------------------------------------------------------------------------------------------
// Pages

enum Node {
    Line(Line),
    Table(Grid),
    Pic(What, Rect, u32),
}

impl Node {
    fn r(&self) -> Rect {
        match self {
            Node::Line(l) => l.r(),
            Node::Table(t) => t.r(),
            Node::Pic(_, r, _) => *r,
        }
    }
}

/// The white strip between two columns.
fn gutter(v: &[Node], within: (f64, f64)) -> Option<(f64, f64)> {
    // Rows with a gap count for their pieces.
    let mut iv: Vec<(f64, f64)> = Vec::new();
    for n in v {
        match n {
            Node::Line(l) => iv.extend(l.segs.iter().map(|s| (s.x0, s.x1))),
            n => iv.push((n.r().x0, n.r().x1)),
        }
    }
    iv.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut end = iv.first()?.1;
    let mut best: Option<(f64, f64)> = None;
    for (a, b) in iv {
        if a - end > 7.0 && best.is_none_or(|g| a - end > g.1 - g.0) {
            let cut = (a + end) / 2.0;
            // Rows on each side, and how well they fill their column.
            let (mut l, mut r, mut fl, mut fr, mut paired) = (0, 0, 0.0, 0.0, 0);
            for n in v {
                if let Node::Line(n) = n {
                    let (x, y): (Vec<&Seg>, Vec<&Seg>) = n.segs.iter().partition(|s| s.x1 <= cut);
                    if !x.is_empty() {
                        l += 1;
                        fl += x.iter().map(|s| s.x1 - s.x0).sum::<f64>();
                    }
                    if !y.is_empty() {
                        r += 1;
                        fr += y.iter().map(|s| s.x1 - s.x0).sum::<f64>();
                    }
                    paired += usize::from(!x.is_empty() && !y.is_empty());
                }
            }
            let left = v.iter().any(|n| n.r().x1 <= cut || matches!(n, Node::Line(_)));
            // Rows side by side at different heights cannot follow each other.
            let clash = left && {
                let lines: Vec<&Line> = v.iter().filter_map(|n| if let Node::Line(l) = n { Some(l) } else { None }).collect();
                lines.iter().enumerate().any(|(i, a)| {
                    lines[i + 1..].iter().take(3).any(|b| {
                        let d = (b.y - a.y).abs();
                        d > 0.15 * a.size.min(b.size) && d < 0.9 * a.size.max(b.size) && ((a.x1 <= cut && b.x0 >= cut) || (b.x1 <= cut && a.x0 >= cut))
                    })
                })
            };
            // Nothing can stand beside a table in the flow of the text.
            let table = v.iter().filter(|n| matches!(n, Node::Table(_))).any(|t| {
                let r = t.r();
                (r.x1 <= cut || r.x0 >= cut)
                    && v.iter().any(|o| {
                        let q = o.r();
                        !matches!(o, Node::Pic(..)) && q.y0 < r.y1 - 2.0 && r.y0 + 2.0 < q.y1 && (if r.x1 <= cut { q.x0 >= cut } else { q.x1 <= cut })
                    })
            });
            if clash || table {
                best = Some((end, a));
            } else if left && l >= 3 && r >= 3 {
                let (fl, fr) = (fl / l as f64 / (end - within.0), fr / r as f64 / (within.1 - a));
                let tabular = paired * 10 > 7 * l.min(r) && fl.min(fr) < 0.62;
                let size = v.iter().find_map(|n| if let Node::Line(l) = n { Some(l.size) } else { None }).unwrap_or(10.0);
                let narrow = (end - within.0).min(within.1 - a) < 11.0 * size;
                if !tabular && !narrow && fl > 0.35 && fr > 0.35 {
                    best = Some((end, a));
                }
            }
        }
        end = end.max(b);
    }
    best
}

fn split_at(v: Vec<Node>, cut: f64) -> (Vec<Node>, Vec<Node>) {
    let (mut a, mut b) = (Vec::new(), Vec::new());
    for n in v {
        match n {
            Node::Line(l) => {
                let (x, y): (Vec<Seg>, Vec<Seg>) = l.segs.into_iter().partition(|s| s.x1 <= cut);
                if !x.is_empty() {
                    a.push(Node::Line(Line::new(x)));
                }
                if !y.is_empty() {
                    b.push(Node::Line(Line::new(y)));
                }
            }
            n if n.r().x1 <= cut => a.push(n),
            n => b.push(n),
        }
    }
    (a, b)
}

type Cols = Vec<(f64, f64, Vec<Node>)>;

/// Every column inside a column.
fn strips(v: Vec<Node>, within: (f64, f64), out: &mut Cols, depth: usize) {
    match gutter(&v, within) {
        Some((a, b)) if depth < 12 => {
            let (l, r) = split_at(v, (a + b) / 2.0);
            strips(l, (within.0, a), out, depth + 1);
            strips(r, (b, within.1), out, depth + 1);
        }
        _ => out.push((within.0, within.1, v)),
    }
}

/// Cuts a page in bands, each with its columns.
fn bands(mut v: Vec<Node>, within: (f64, f64), out: &mut Vec<Cols>, depth: usize) {
    if v.is_empty() {
        return;
    }
    v.sort_by(|a, b| a.r().y0.total_cmp(&b.r().y0));
    if depth < 30 && v.len() > 1 {
        if let Some((a, b)) = gutter(&v, within) {
            let (l, r) = split_at(v, (a + b) / 2.0);
            let mut cols: Cols = Vec::new();
            strips(l, (within.0, a), &mut cols, 0);
            strips(r, (b, within.1), &mut cols, 0);
            out.push(cols);
            return;
        }
        let mut end = v[0].r().y1;
        let mut best: Option<(usize, usize)> = None;
        for k in 1..v.len() {
            let y = v[k].r().y0;
            if y > end - 1.5 {
                for (n, part) in [(k, &v[..k]), (v.len() - k, &v[k..])] {
                    if n > 1 && best.is_none_or(|b| n > b.1) && gutter(part, within).is_some() {
                        best = Some((k, n));
                    }
                }
            }
            end = end.max(v[k].r().y1);
        }
        if let Some((k, _)) = best {
            let b = v.split_off(k);
            bands(v, within, out, depth + 1);
            bands(b, within, out, depth + 1);
            return;
        }
    }
    match out.last_mut() {
        Some(c) if c.len() == 1 => c[0].2.extend(v),
        _ => out.push(vec![(within.0, within.1, v)]),
    }
}

struct Prep {
    rows: Vec<Vec<Seg>>,
    figs: Vec<Fig>,
    grids: Vec<tables::Raw>,
    marks: Marks,
    areas: Vec<Area>,
    rules: Vec<Rule>,
    boxes: Vec<Vec<Seg>>,
    pics: Vec<super::scan::Pic>,
}

fn overlap(a: Rect, b: Rect) -> bool {
    a.x0 < b.x1 && b.x0 < a.x1 && a.y0 < b.y1 && b.y0 < a.y1
}

fn prepare(s: &Sheet) -> Prep {
    let mut rows = rows(&s.glyphs);
    let mut marks = Marks { links: s.links.clone(), ..Default::default() };
    let (mut rules, mut areas) = (s.rules.clone(), s.areas.clone());
    // Lines under and through the letters.
    rules.retain(|r| {
        if !r.across || r.to - r.from < 1.0 {
            return true;
        }
        for row in &rows {
            for g in row {
                let d = r.at - g.y;
                let thin = r.width < 0.16 * g.size;
                let inside = r.from > g.x0 - 0.35 * g.size && r.to < g.x1 + 0.35 * g.size;
                let edge = |x: f64| g.letters.iter().any(|l| (l.x0 - x).abs() < 0.12 * g.size || (l.x1 - x).abs() < 0.12 * g.size);
                if !thin || !inside || !(edge(r.from) || edge(r.to)) {
                    continue;
                }
                let area = Rect::new(r.from - 0.5, g.y - 0.6 * g.size, r.to + 0.5, g.y + 0.1 * g.size);
                if d > 0.02 * g.size && d < 0.28 * g.size {
                    marks.under.push((area, r.color));
                    return false;
                }
                if d < -0.15 * g.size && d > -0.45 * g.size {
                    marks.strike.push(area);
                    return false;
                }
            }
        }
        true
    });
    // Colours behind words.
    areas.retain(|a| {
        let mid = a.r.center().y;
        let hit = rows.iter().flatten().find(|g| {
            let h = a.r.height();
            mid > g.y - g.size && mid < g.y + 0.3 * g.size && h > 0.75 * g.size && h < 1.6 * g.size && a.r.x0 > g.x0 - 0.3 * g.size && a.r.x1 < g.x1 + 0.3 * g.size
        });
        if let Some(g) = hit.filter(|_| a.alpha > 0.9) {
            marks.shade.push((Rect::new(a.r.x0 - 0.5, g.y - g.size, a.r.x1 + 0.5, g.y + 0.3 * g.size), a.color));
            return false;
        }
        true
    });
    // Tables.
    let mut letters = s.glyphs.clone();
    let grids = tables::find(&mut rules, &mut areas, &mut letters, s);
    if !grids.is_empty() {
        rows = self::rows(&letters);
    }
    // Pictures made of drawings.
    let mut list: Vec<(Rect, HashSet<u32>)> = Vec::new();
    let mut parts: Vec<(Rect, u32)> = s.rest.clone();
    if rules.len() + areas.len() > 250 {
        parts.extend(rules.drain(..).map(|r| (tables::rect(&r), r.op)));
        parts.extend(areas.drain(..).map(|a| (a.r, a.op)));
    }
    for (r, op) in parts {
        list.push((r, HashSet::from([op])));
    }
    let mut figs = merge(list, s.w * s.h);
    if !figs.is_empty() {
        // Straight lines and rectangles of the same drawing.
        let near = |r: Rect, figs: &mut Vec<Fig>, op: u32| match figs.iter_mut().find(|f| overlap(f.r, r) && f.ops.len() > 1) {
            Some(f) => {
                f.r = f.r.union(r);
                f.ops.insert(op);
                false
            }
            None => true,
        };
        for _ in 0..2 {
            rules.retain(|r| near(tables::rect(r), &mut figs, r.op));
            areas.retain(|a| near(a.r, &mut figs, a.op));
        }
        figs = merge(figs.into_iter().map(|f| (f.r, f.ops)).collect(), s.w * s.h);
    }
    // A picture between two layers of a drawing belongs to it.
    let mut pics = s.pics.clone();
    pics.retain(|p| {
        let hit = figs.iter_mut().find(|f| overlap(f.r, p.r) && f.ops.iter().any(|o| *o < p.op) && f.ops.iter().any(|o| *o > p.op));
        if let Some(f) = hit {
            f.r = f.r.union(p.r);
            f.ops.insert(p.op);
            return false;
        }
        true
    });
    // Words inside a drawing keep their exact place.
    let mut boxes = Vec::new();
    for f in figs.iter().filter(|f| f.ops.len() > 6 && f.r.area() < 0.75 * s.w * s.h) {
        for row in &mut rows {
            let (inside, keep): (Vec<Seg>, Vec<Seg>) = row.drain(..).partition(|g| f.r.contains(Point::new(g.x0, g.y - 0.3 * g.size)) && f.r.contains(Point::new(g.x1, g.y - 0.3 * g.size)));
            *row = keep;
            boxes.extend(inside.into_iter().map(|s| vec![s]));
        }
    }
    rows.retain(|r| !r.is_empty());
    Prep { rows, figs, grids, marks, areas, rules, boxes, pics }
}

/// Joins the drawings that touch, until few are left.
fn merge(mut v: Vec<(Rect, HashSet<u32>)>, page: f64) -> Vec<Fig> {
    let one = |v: Vec<(Rect, HashSet<u32>)>| {
        let mut f = Fig { r: v[0].0, ..Default::default() };
        for (r, o) in v {
            f.r = f.r.union(r);
            f.ops.extend(o);
        }
        vec![f]
    };
    if v.is_empty() {
        return Vec::new();
    }
    if v.len() > 3000 {
        return one(v);
    }
    loop {
        let before = v.len();
        let mut i = 0;
        while i < v.len() {
            let mut j = i + 1;
            while j < v.len() {
                if overlap(v[i].0.inflate(3.0, 3.0), v[j].0) {
                    let (r, o) = v.swap_remove(j);
                    v[i].0 = v[i].0.union(r);
                    v[i].1.extend(o);
                } else {
                    j += 1;
                }
            }
            i += 1;
        }
        if v.len() == before {
            break;
        }
    }
    let total: f64 = v.iter().map(|r| r.0.area()).sum();
    if v.len() > 40 || (total > 0.8 * page && v.len() > 3) {
        return one(v);
    }
    v.into_iter().map(|(r, ops)| Fig { r, ops, pic: None }).collect()
}

/// What belongs to the header and to the footer of a page.
#[derive(Default, Clone)]
struct Run {
    /// Rows from the top and from the bottom.
    rows: (usize, usize),
    /// Tables, by their number.
    top: Vec<usize>,
    end: Vec<usize>,
    /// Pictures, areas, lines and drawings that come back, by their number.
    pics: Vec<usize>,
    areas: Vec<usize>,
    rules: Vec<usize>,
    figs: Vec<usize>,
}

/// Rows and tables of the top or the bottom that come back on the neighbouring pages.
fn running(preps: &[Prep], sheets: &[Sheet]) -> Vec<Run> {
    struct Item {
        text: String,
        y: f64,
        x: (f64, f64),
        table: Option<usize>,
    }
    let clean = |t: String| -> String {
        let t: String = t.chars().map(|c| if c.is_ascii_digit() { '#' } else { c }).collect();
        t.trim_matches(|c: char| !c.is_alphanumeric() && c != '#').replace("###", "#").replace("##", "#")
    };
    let items: Vec<Vec<Item>> = preps
        .iter()
        .map(|p| {
            let mut v: Vec<Item> = p.rows.iter().map(|r| Item { text: clean(r.iter().map(|s| s.text()).collect::<Vec<_>>().join(" ")), y: r[0].y, x: (r[0].x0, r[r.len() - 1].x1), table: None }).collect();
            v.extend(p.grids.iter().enumerate().map(|(i, g)| {
                let r = g.r();
                Item { text: format!("{}/{:.0}/{}", clean(g.text()), r.height() / 3.0, r.x0.round()), y: r.y1, x: (r.x0, r.x1), table: Some(i) }
            }));
            v.sort_by(|a, b| a.y.total_cmp(&b.y));
            v
        })
        .collect();
    (0..preps.len())
        .map(|i| {
            let others: Vec<usize> = [i.checked_sub(1), Some(i + 1), i.checked_sub(2), Some(i + 2)].into_iter().flatten().filter(|j| *j < preps.len() && (sheets[*j].h - sheets[i].h).abs() < 2.0).collect();
            // Same left edge, right edge or middle.
            let place = |a: (f64, f64), b: (f64, f64)| (a.0 - b.0).abs() < 3.0 || (a.1 - b.1).abs() < 3.0 || (a.0 + a.1 - b.0 - b.1).abs() < 6.0;
            let back = |k: &Item| others.iter().any(|j| items[*j].iter().any(|o| o.table.is_some() == k.table.is_some() && o.text == k.text && (o.y - k.y).abs() < 2.0 && place(o.x, k.x)));
            let h = sheets[i].h;
            let v = &items[i];
            let n = v.len();
            let high = |k: &Item| k.table.map_or(k.y, |t| preps[i].grids[t].r().y0);
            let mut run = Run::default();
            let mut top = 0;
            while top < n.min(8) && high(&v[top]) < 0.17 * h && v[top].y < 0.35 * h && back(&v[top]) {
                match v[top].table {
                    Some(t) => run.top.push(t),
                    None => run.rows.0 += 1,
                }
                top += 1;
            }
            let mut end = 0;
            while end < (n - top).min(8) && high(&v[n - 1 - end]) > 0.8 * h && back(&v[n - 1 - end]) {
                match v[n - 1 - end].table {
                    Some(t) => run.end.push(t),
                    None => run.rows.1 += 1,
                }
                end += 1;
            }
            // Marks laid outside the text, or on every page.
            let near = |a: Rect, b: Rect| (a.x0 - b.x0).abs() + (a.y0 - b.y0).abs() + (a.x1 - b.x1).abs() + (a.y1 - b.y1).abs() < 2.0;
            let from = v.get(top).map_or(0.3 * h, |k| high(k) - 8.0);
            let to = if end < n { v[n - 1 - end].y } else { 0.7 * h };
            let out = |r: Rect| r.y1 < from || r.y0 > to + 1.0;
            let around = &others[..others.len().min(2)];
            let every = |f: &dyn Fn(usize) -> bool, r: Rect| {
                let hits = around.iter().filter(|j| f(**j)).count();
                hits > 0 && (out(r) || (hits == around.len() && preps.len() > 2))
            };
            for (k, a) in preps[i].pics.iter().enumerate() {
                if every(&|j| preps[j].pics.iter().any(|b| b.id == a.id && near(a.r, b.r)), a.r) {
                    run.pics.push(k);
                }
            }
            for (k, a) in preps[i].areas.iter().enumerate() {
                if every(&|j| preps[j].areas.iter().any(|b| b.color == a.color && near(a.r, b.r)), a.r) {
                    run.areas.push(k);
                }
            }
            for (k, a) in preps[i].rules.iter().enumerate() {
                let r = tables::rect(a);
                if every(&|j| preps[j].rules.iter().any(|b| b.color == a.color && near(r, tables::rect(b))), r) {
                    run.rules.push(k);
                }
            }
            for (k, a) in preps[i].figs.iter().enumerate() {
                if every(&|j| preps[j].figs.iter().any(|b| b.ops.len() == a.ops.len() && near(a.r, b.r)), a.r) {
                    run.figs.push(k);
                }
            }
            run
        })
        .collect()
}

pub fn layout(book: &mut Book) -> Layout {
    use rayon::prelude::*;
    let mut preps: Vec<Prep> = book.pages.par_iter().map(prepare).collect();
    let runs = running(&preps, &book.pages);
    let families: Vec<(Rc<str>, bool)> = book
        .fonts
        .iter()
        .map(|f| {
            let (n, known) = family(f);
            (Rc::from(n.as_str()), known)
        })
        .collect();
    // The size most letters have.
    let mut sizes: HashMap<u32, usize> = HashMap::new();
    for l in book.pages.iter().flat_map(|p| &p.glyphs) {
        *sizes.entry((l.size * 2.0).round() as u32).or_default() += 1;
    }
    let body = sizes.iter().max_by_key(|s| (*s.1, *s.0)).map_or(10.0, |s| *s.0 as f64 / 2.0).max(4.0);
    let mut fonts = Fonts::default();
    let mut out = Layout::default();
    let numbers = numbers(&preps, &runs);
    // The left and right edges most pages share.
    let edges = edges(&preps, &book.pages);
    for (i, p) in preps.iter_mut().enumerate() {
        let sheet = &book.pages[i];
        out.pages.push(page(sheet, p, &runs[i], edges[i], &mut fonts, &families, &book.fonts, body, numbers[i]));
    }
    // Drawings that come back on every page belong to the header.
    out.fonts = families.into_iter().map(|f| f.0).collect();
    out
}

/// The numbers printed at the top or the bottom of the pages, when they follow each other.
fn numbers(preps: &[Prep], runs: &[Run]) -> Vec<Option<i64>> {
    let found: Vec<HashSet<i64>> = preps
        .iter()
        .zip(runs)
        .map(|(p, r)| {
            let n = p.rows.len();
            let rows = p.rows[..r.rows.0].iter().chain(&p.rows[n - r.rows.1..]);
            let mut texts: Vec<String> = rows.flatten().map(Seg::text).collect();
            texts.extend(r.top.iter().chain(&r.end).map(|t| p.grids[*t].text()));
            texts.iter().flat_map(|s| s.split(|c: char| !c.is_alphanumeric())).filter_map(|n| n.parse::<i64>().ok()).collect()
        })
        .collect();
    let mut count: HashMap<i64, usize> = HashMap::new();
    for (i, f) in found.iter().enumerate() {
        for n in f {
            *count.entry(n - i as i64).or_default() += 1;
        }
    }
    let best = count.into_iter().filter(|c| c.1 > 1).max_by_key(|c| (c.1, -c.0.abs())).map(|c| c.0);
    found.iter().enumerate().map(|(i, f)| best.map(|b| b + i as i64).filter(|n| f.contains(n))).collect()
}

fn edges(preps: &[Prep], sheets: &[Sheet]) -> Vec<(f64, f64)> {
    let own: Vec<Option<(f64, f64)>> = preps
        .iter()
        .map(|p| {
            let a = p.rows.iter().flatten().map(|s| s.x0).chain(p.grids.iter().map(|g| g.r().x0)).fold(f64::MAX, f64::min);
            let b = p.rows.iter().flatten().map(|s| s.x1).chain(p.grids.iter().map(|g| g.r().x1)).fold(f64::MIN, f64::max);
            (a < b).then_some((a, b))
        })
        .collect();
    let mode = |v: Vec<f64>, low: bool| -> Option<f64> {
        let mut v = v;
        v.sort_by(f64::total_cmp);
        if !low {
            v.reverse();
        }
        // The outermost place that several pages share.
        v.iter().copied().find(|x| v.iter().filter(|y| (*y - x).abs() < 1.0).count() * 3 >= v.len())
    };
    (0..preps.len())
        .map(|i| {
            let s = &sheets[i];
            let alike = |j: &usize| (sheets[*j].w - s.w).abs() < 1.0 && (sheets[*j].h - s.h).abs() < 1.0;
            let a = mode((0..preps.len()).filter(alike).filter_map(|j| own[j].map(|o| o.0)).collect(), true).unwrap_or(72.0);
            let b = mode((0..preps.len()).filter(alike).filter_map(|j| own[j].map(|o| o.1)).collect(), false).unwrap_or(s.w - 72.0);
            let a = a.clamp(0.0, 0.45 * s.w);
            let mut b = b.clamp(0.55 * s.w, s.w);
            // Ragged text stops before its margin, which is most often as wide as the left one.
            let mirror = s.w - a;
            if mirror > b && mirror - b < 0.12 * s.w {
                let reach = preps[i].rows.iter().flatten().filter(|g| (g.x1 - b).abs() < 1.0).count();
                if reach < 3 {
                    b = mirror;
                }
            }
            (a, b)
        })
        .collect()
}

#[allow(clippy::too_many_arguments)]
fn page(sheet: &Sheet, p: &mut Prep, run: &Run, edge: (f64, f64), fonts: &mut Fonts, families: &[(Rc<str>, bool)], infos: &[FontInfo], body: f64, number: Option<i64>) -> Page {
    let mut out = Page { w: sheet.w, h: sheet.h, figs: std::mem::take(&mut p.figs), ..Default::default() };
    let mut rows = std::mem::take(&mut p.rows);
    let feet = rows.split_off(rows.len() - run.rows.1);
    let mut body_rows = rows.split_off(run.rows.0);
    // Lines at the very edge of the paper have no room to move: they get boxes.
    if feet.is_empty() {
        while body_rows.len() > 1 && p.boxes.len() < 40 {
            let r = &body_rows[body_rows.len() - 1];
            if r[0].y < sheet.h - 26.0 {
                break;
            }
            p.boxes.extend(body_rows.pop().unwrap().into_iter().map(|s| vec![s]));
        }
    }
    let heads = rows;
    // The usual distance between lines.
    let mut steps: Vec<f64> = body_rows
        .windows(2)
        .filter(|w| (w[0][0].size - w[1][0].size).abs() < 0.3 && w[0][0].x0 < w[1][0].x1 && w[1][0].x0 < w[0][0].x1)
        .map(|w| (w[1][0].y - w[0][0].y) / w[1][0].size)
        .filter(|s| (0.9..2.6).contains(s))
        .collect();
    steps.sort_by(f64::total_cmp);
    // The first step that comes back often enough.
    let usual = steps.iter().copied().find(|s| steps.iter().filter(|t| (*t - s).abs() < 0.04).count() * 5 >= steps.len().max(5)).or(steps.first().copied()).unwrap_or(1.2).clamp(1.05, 2.2) + 0.02;
    // Distances between full lines that come back.
    let mut often: Vec<f64> = Vec::new();
    for t in &steps {
        let n = steps.iter().filter(|u| (*u - t).abs() < 0.02).count();
        if n >= 3 && n * 12 >= steps.len() && *t < 2.6 && often.last().is_none_or(|l| t - l > 0.02) {
            often.push(*t);
        }
    }
    out.number = number;
    let mut mk = Maker { fonts, families, infos, marks: std::mem::take(&mut p.marks), usual, steps: often, body, number: out.number };
    let to_line = |v: &Vec<Vec<Seg>>| v.iter().map(|r| Line::new(r.clone())).collect::<Vec<_>>();
    let mut grids: Vec<Option<tables::Raw>> = std::mem::take(&mut p.grids).into_iter().map(Some).collect();
    let mut marks = Marked::default();
    let pull = |v: &[usize], k: usize| v.contains(&k);
    // Marks that come back go to the header, or to the footer when they stand low.
    for (k, q) in p.pics.iter().enumerate().filter(|(k, _)| pull(&run.pics, *k)) {
        marks.push(sheet.h, q.r, Kind::Pic(What::Image(q.id)), q.op, k as i64);
    }
    for (k, q) in p.areas.iter().enumerate().filter(|(k, _)| pull(&run.areas, *k)) {
        marks.push(sheet.h, q.r, Kind::Area(q.color, q.alpha), q.op, k as i64);
    }
    for (k, q) in p.rules.iter().enumerate().filter(|(k, _)| pull(&run.rules, *k)) {
        marks.push(sheet.h, tables::rect(q), Kind::Line(*q), q.op, k as i64);
    }
    for k in &run.figs {
        let f = &out.figs[*k];
        marks.push(sheet.h, f.r, Kind::Pic(What::Fig(*k)), f.ops.iter().min().copied().unwrap_or(0), *k as i64);
    }
    let drop = |n: usize, gone: &[usize]| (0..n).map(|k| !gone.contains(&k)).collect::<Vec<bool>>();
    let mut keep = drop(p.pics.len(), &run.pics).into_iter();
    p.pics.retain(|_| keep.next().unwrap());
    let mut keep = drop(p.areas.len(), &run.areas).into_iter();
    p.areas.retain(|_| keep.next().unwrap());
    let mut keep = drop(p.rules.len(), &run.rules).into_iter();
    p.rules.retain(|_| keep.next().unwrap());

    let (mut head_end, mut foot_start) = (0.0, sheet.h);
    for (rows, list, top, floats) in [(heads, &run.top, true, marks.top), (feet, &run.end, false, marks.end)] {
        if rows.is_empty() && list.is_empty() && floats.is_empty() {
            continue;
        }
        let mut key: Vec<(String, i64)> = rows
            .iter()
            .map(|r| {
                let t = r.iter().map(|s| s.text()).collect::<Vec<_>>().join(" ");
                (out.number.map_or(t.clone(), |n| t.replace(&n.to_string(), "#")), r[0].y.round() as i64)
            })
            .collect();
        key.extend(floats.iter().map(|f| (String::new(), (f.r.x0 + 7.0 * f.r.y0 + 31.0 * f.r.width() + 97.0 * f.r.height()).round() as i64)));
        let mut nodes: Vec<Node> = to_line(&rows).into_iter().map(Node::Line).collect();
        for t in list {
            if let Some(raw) = grids[*t].take() {
                let text = raw.text();
                key.push((out.number.map_or(text.clone(), |n| text.replace(&n.to_string(), "#")), raw.r().y0.round() as i64));
                nodes.push(Node::Table(tables::fill(raw, &mut mk)));
            }
        }
        let empty = nodes.is_empty();
        let start = if empty { if top { 20.0 } else { sheet.h - 20.0 } } else { tops(&nodes).max(0.0) - 0.5 };
        let mut cursor = start;
        let mut blocks = Vec::new();
        stack(nodes, edge, &mut cursor, &mut mk, &mut blocks);
        if empty {
            cursor += 0.7;
        }
        if !floats.is_empty() {
            if !matches!(blocks.first(), Some(Block::Para(_))) {
                blocks.insert(0, Block::Para(spacer(0.7)));
            }
            if let Some(Block::Para(q)) = blocks.first_mut() {
                q.floats = floats;
            }
        }
        let distance = if top { start.max(0.0) } else { (sheet.h - cursor).max(0.0) };
        let made = Head { key, blocks, distance };
        if top {
            out.head = made;
            head_end = cursor;
        } else {
            out.foot = made;
            foot_start = start;
        }
    }
    mk.number = None;

    // What the page is made of.
    let mut nodes: Vec<Node> = to_line(&body_rows).into_iter().map(Node::Line).collect();
    for g in grids.into_iter().flatten() {
        nodes.push(Node::Table(tables::fill(g, &mut mk)));
    }
    let mut floats: Vec<Float> = Vec::new();
    let mut pics: Vec<(What, Rect, u32, usize)> = p.pics.iter().map(|q| (What::Image(q.id), q.r, q.op, 99)).collect();
    pics.extend(out.figs.iter().enumerate().filter(|(i, _)| !run.figs.contains(i)).map(|(i, f)| (What::Fig(i), f.r, f.ops.iter().min().copied().unwrap_or(0), f.ops.len())));
    for (what, r, z, parts) in &pics {
        let clear = |o: Rect| !overlap(o, r.inflate(-1.0, -1.0));
        let alone = nodes.iter().all(|n| match n {
            Node::Line(l) => l.segs.iter().all(|s| clear(Rect::new(s.x0, s.y - 0.75 * s.size, s.x1, s.y + 0.1 * s.size))),
            n => clear(n.r()),
        }) && pics.iter().all(|o| o.0 == *what || clear(o.1))
            && !p.areas.iter().any(|a| overlap(a.r, *r))
            && !p.boxes.iter().any(|b| overlap(Rect::new(b[0].x0, b[0].y - b[0].size, b[0].x1, b[0].y), *r));
        if alone && *parts > 3 && r.height() > 14.0 && r.width() > 14.0 && r.width() < edge.1 - edge.0 + 80.0 && r.y1 < sheet.h - 20.0 && r.y0 > 20.0 {
            nodes.push(Node::Pic(*what, *r, *z));
        } else {
            let behind = nodes.iter().any(|n| overlap(n.r(), *r)) || p.boxes.iter().any(|b| r.contains(Point::new(b[0].x0, b[0].y)));
            floats.push(Float { r: *r, kind: Kind::Pic(*what), behind, z: *z });
        }
    }
    floats.extend(p.areas.iter().map(|a| Float { r: a.r, kind: Kind::Area(a.color, a.alpha), behind: true, z: a.op }));
    floats.extend(p.rules.iter().map(|r| Float { r: tables::rect(r), kind: Kind::Line(*r), behind: true, z: r.op }));
    for b in std::mem::take(&mut p.boxes) {
        let l = Line::new(b);
        let z = l.segs[0].letters[0].op;
        let r = l.r();
        let (a, b) = (r.x0, r.x1 + 3.0);
        let mut cursor = l.y - 1.2 * l.size;
        let top = cursor;
        let blocks = mk.paras(vec![l], (a, b), &mut cursor);
        floats.push(Float { r: Rect::new(a, top, b, cursor + 1.0), kind: Kind::Text(blocks), behind: false, z });
    }

    let first = nodes.iter().map(|n| n.r().y0).fold(f64::MAX, f64::min);
    let last = nodes.iter().map(|n| n.r().y1).fold(0.0, f64::max);
    let top = if first < sheet.h { (first - 0.4 * body).clamp(0.0, sheet.h * 0.6) } else { 72.0 };
    // Room under the last line, so that small differences never push it to another page.
    let bottom = (sheet.h - last - 30.0).clamp(0.0, 72.0);
    // A header or a footer that touches the text would push it: it floats instead.
    if first < head_end + 1.0 && !out.head.blocks.is_empty() {
        afloat(&mut out.head, edge, true, sheet.h);
    }
    if foot_start < last + 12.0 && !out.foot.blocks.is_empty() {
        afloat(&mut out.foot, edge, false, sheet.h);
    }
    out.margins = [edge.0, top, sheet.w - edge.1, bottom];

    let mut cuts = Vec::new();
    bands(nodes, edge, &mut cuts, 0);
    let mut cursor = top;
    for cols in cuts {
        let mut band = Band::default();
        let n = cols.len();
        let lone = cols.iter().any(|c| c.2.len() == 1 && matches!(c.2[0], Node::Table(_)));
        let short = |c: &(f64, f64, Vec<Node>)| c.2.iter().filter(|n| matches!(n, Node::Line(_))).count() < 9 && !c.2.iter().any(|n| matches!(n, Node::Table(_)));
        if n > 1 && (n > 4 || lone || cols.iter().all(short)) {
            // A few lines side by side: a table without lines rather than columns of text.
            if out.bands.last().is_none_or(|b| b.cols.len() > 1) {
                out.bands.push(Band { cols: vec![edge], blocks: Vec::new() });
            }
            let last = out.bands.last_mut().unwrap();
            columns(cols, edge, &mut cursor, &mut mk, &mut last.blocks);
            continue;
        }
        if n > 1 && let Some(last) = out.bands.last_mut() {
            // The columns start together, under the text above.
            let first = cols.iter().map(|c| tops(&c.2)).fold(f64::MAX, f64::min);
            if first - cursor > 0.7 {
                last.blocks.push(Block::Para(spacer(first - cursor)));
                cursor = first;
            }
        }
        let start = cursor;
        for (c, (x0, x1, mut list)) in cols.into_iter().enumerate() {
            // A picture beside other things keeps its place on the page.
            let spans: Vec<(f64, f64)> = list.iter().map(|n| (n.r().y0, n.r().y1)).collect();
            let mut k = 0;
            list.retain(|n| {
                k += 1;
                let Node::Pic(what, r, z) = n else { return true };
                let beside = spans.iter().enumerate().any(|(i, s)| i + 1 != k && s.0 < r.y1 - 1.0 && r.y0 + 1.0 < s.1);
                if beside {
                    floats.push(Float { r: *r, kind: Kind::Pic(*what), behind: false, z: *z });
                }
                !beside
            });
            let mut at = start;
            if c > 0 {
                band.blocks.push(Block::NextColumn);
                at += 0.7;
            }
            // A space above the first line of a column may be lost: a line of its own keeps it.
            if n > 1 {
                let first = tops(&list);
                if first - at > 0.7 {
                    band.blocks.push(Block::Para(spacer(first - at)));
                    at = first;
                }
            }
            band.cols.push((x0, x1));
            flow(list, (x0, x1), &mut at, &mut mk, &mut band.blocks);
            cursor = if c == 0 { at } else { cursor.max(at) };
        }
        match out.bands.last_mut() {
            Some(b) if n == 1 && b.cols.len() == 1 => b.blocks.append(&mut band.blocks),
            _ => out.bands.push(band),
        }
    }
    if out.bands.is_empty() {
        out.bands.push(Band { cols: vec![edge], blocks: Vec::new() });
    }
    floats.sort_by_key(|f| f.z);
    // Everything that floats hangs on the first paragraph of the page.
    let b = &mut out.bands[0];
    if !matches!(b.blocks.first(), Some(Block::Para(_))) {
        b.blocks.insert(0, Block::Para(spacer(0.7)));
    }
    if let Block::Para(q) = &mut b.blocks[0] {
        q.floats = floats;
        // The page starts at its first line: a space above it could be lost.
        out.margins[1] += std::mem::take(&mut q.before);
    }
    out
}

/// Where the first line of a column starts, or a little above.
fn tops(list: &[Node]) -> f64 {
    list.iter().map(|n| if let Node::Line(l) = n { l.y - 1.08 * l.tall() } else { n.r().y0 }).fold(f64::MAX, f64::min)
}

/// An empty paragraph of a given height.
pub fn spacer(h: f64) -> Para {
    Para {
        pieces: Vec::new(),
        align: Align::Left,
        left: 0.0,
        right: 0.0,
        first: 0.0,
        stops: Vec::new(),
        pitch: Pitch::Exact(h.max(0.7)),
        before: 0.0,
        after: 0.0,
        rtl: false,
        mark: None,
        heading: 0,
        end: Look { family: "Arial".into(), size: 2, scale: 100, ..Default::default() },
        floats: Vec::new(),
        tall: h,
    }
}

fn flow(list: Vec<Node>, col: (f64, f64), at: &mut f64, mk: &mut Maker<'_>, out: &mut Vec<Block>) {
    let mut lines: Vec<Line> = Vec::new();
    let mut list = list;
    list.sort_by(|a, b| a.r().y0.total_cmp(&b.r().y0));
    for n in list {
        match n {
            Node::Line(l) => lines.push(l),
            n => {
                lines.sort_by(|a, b| a.y.total_cmp(&b.y));
                out.extend(mk.paras(std::mem::take(&mut lines), col, at));
                let gap = n.r().y0 - *at;
                match n {
                    Node::Pic(what, r, _) => {
                        let mut q = spacer(1.0);
                        q.pitch = Pitch::Times(1.0);
                        q.before = gap.max(0.0);
                        q.left = r.x0 - col.0;
                        q.right = (col.1 - r.x1 - 6.0).min(0.0);
                        let (a, b) = (r.x0 - col.0, col.1 - r.x1);
                        if (a - b).abs() < 2.0 && a > 4.0 {
                            q.left = 0.0;
                            q.right = 0.0;
                            q.align = Align::Center;
                        }
                        q.pieces.push(Piece::Pic(what, r.width(), r.height()));
                        *at = at.max(r.y0) + r.height() + 0.25;
                        out.push(Block::Para(q));
                    }
                    Node::Table(mut t) => {
                        match out.last_mut() {
                            Some(Block::Para(q)) if gap >= 0.0 => {
                                q.after = gap;
                                *at += gap;
                            }
                            Some(Block::Para(_)) => {}
                            _ => {
                                let h = gap.max(0.7);
                                out.push(Block::Para(spacer(h)));
                                *at += h;
                            }
                        }
                        t.x -= col.0;
                        *at += t.height();
                        out.push(Block::Table(t));
                    }
                    Node::Line(_) => {}
                }
            }
        }
    }
    lines.sort_by(|a, b| a.y.total_cmp(&b.y));
    out.extend(mk.paras(lines, col, at));
}

/// The content of a cell. Columns inside it become a table without lines.
pub fn cell(rows: Vec<Vec<Seg>>, col: (f64, f64), at: &mut f64, mk: &mut Maker<'_>) -> Vec<Block> {
    let nodes: Vec<Node> = rows.into_iter().filter(|r| !r.is_empty()).map(|r| Node::Line(Line::new(r))).collect();
    let mut out = Vec::new();
    stack(nodes, col, at, mk, &mut out);
    out
}

/// Lays out things one under the other, with columns as tables.
fn stack(nodes: Vec<Node>, col: (f64, f64), at: &mut f64, mk: &mut Maker<'_>, out: &mut Vec<Block>) {
    let mut cuts = Vec::new();
    bands(nodes, col, &mut cuts, 0);
    for cols in cuts {
        if cols.len() == 1 {
            for (a, b, list) in cols {
                flow(list, (a, b), at, mk, out);
            }
        } else {
            columns(cols, col, at, mk, out);
        }
    }
}

/// Puts a header or a footer in a box of its own, that takes no room.
fn afloat(h: &mut Head, edge: (f64, f64), top: bool, page: f64) {
    let mut list = std::mem::take(&mut h.blocks);
    let mut line = spacer(0.7);
    if let Some(Block::Para(q)) = list.first_mut() {
        line.floats = std::mem::take(&mut q.floats);
    }
    let (y0, y1) = if top { (h.distance, page * 0.4) } else { (page * 0.6, page - h.distance) };
    let tall = list.iter().map(height).sum::<f64>() + 4.0;
    let r = if top { Rect::new(edge.0, y0, edge.1, (y0 + tall).min(y1)) } else { Rect::new(edge.0, (y1 - tall + 4.0).max(y0), edge.1, y1 + 4.0) };
    line.floats.push(Float { r, kind: Kind::Text(list), behind: false, z: 1 << 20 });
    h.blocks = vec![Block::Para(line)];
    h.distance = 1.0;
}

/// The room that a block was laid in.
fn height(b: &Block) -> f64 {
    match b {
        Block::Para(p) => p.tall + p.before + p.after,
        Block::Table(t) => t.height(),
        Block::NextColumn => 0.0,
    }
}

/// Marks of the header and of the footer.
#[derive(Default)]
struct Marked {
    top: Vec<Float>,
    end: Vec<Float>,
}

impl Marked {
    fn push(&mut self, h: f64, r: Rect, kind: Kind, z: u32, _k: i64) {
        let list = if r.center().y > 0.6 * h && r.height() < 0.4 * h { &mut self.end } else { &mut self.top };
        list.push(Float { r, kind, behind: true, z });
    }
}

/// Columns as a table without lines.
fn columns(cols: Cols, col: (f64, f64), at: &mut f64, mk: &mut Maker<'_>, out: &mut Vec<Block>) {
    let top = cols.iter().map(|c| tops(&c.2)).fold(f64::MAX, f64::min).max(*at);
    let gap = top - *at;
    match out.last_mut() {
        Some(Block::Para(q)) => q.after += gap,
        Some(_) => out.push(Block::Para(spacer(gap))),
        None if gap > 0.7 => out.push(Block::Para(spacer(gap))),
        None => {}
    }
    *at += gap;
    let start = *at;
    let mut grid = Grid { x: cols[0].0 - col.0, y: start, ..Default::default() };
    let n = cols.len();
    let edges: Vec<f64> = cols.iter().map(|c| c.0).chain([cols[n - 1].1]).collect();
    let mut end = start;
    for (i, (a, _, list)) in cols.into_iter().enumerate() {
        let mut y = start;
        let mut blocks = Vec::new();
        flow(list, (a, edges[i + 1]), &mut y, mk, &mut blocks);
        end = end.max(y);
        grid.widths.push(edges[i + 1] - a);
        grid.cells.push(tables::Cell { x: i, y: 0, cols: 1, rows: 1, blocks, ..Default::default() });
    }
    grid.heights.push(end - start);
    *at = end;
    out.push(Block::Table(grid));
}
