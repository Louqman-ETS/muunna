//! Tables: grids drawn with lines or coloured cells, and columns between horizontal lines.

use super::blocks::{self, Block, Maker, Seg};
use super::scan::{Area, Letter, Rule, Sheet};
use hayro::kurbo::{Point, Rect};
use std::collections::HashMap;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Border {
    pub width: f64,
    pub color: [u8; 3],
    pub dashed: bool,
}

#[derive(Clone, Debug, Default)]
pub struct Cell {
    pub x: usize,
    pub y: usize,
    pub cols: usize,
    pub rows: usize,
    pub fill: Option<[u8; 3]>,
    /// Top, left, bottom, right.
    pub borders: [Option<Border>; 4],
    pub blocks: Vec<Block>,
}

/// A cell before its text is laid.
#[derive(Clone, Copy, Default)]
struct Frame {
    x: usize,
    y: usize,
    cols: usize,
    rows: usize,
    fill: Option<[u8; 3]>,
    borders: [Option<Border>; 4],
}

#[derive(Clone, Debug, Default)]
pub struct Grid {
    pub x: f64,
    pub y: f64,
    pub widths: Vec<f64>,
    pub heights: Vec<f64>,
    pub cells: Vec<Cell>,
    /// Room inside the cells, left and right.
    pub pad: (f64, f64),
}

impl Grid {
    pub fn height(&self) -> f64 {
        self.heights.iter().sum()
    }
    pub fn r(&self) -> Rect {
        Rect::new(self.x, self.y, self.x + self.widths.iter().sum::<f64>(), self.y + self.height())
    }
}

pub struct Raw {
    xs: Vec<f64>,
    ys: Vec<f64>,
    cells: Vec<(Frame, Vec<Vec<Seg>>)>,
}

impl Raw {
    pub fn r(&self) -> Rect {
        Rect::new(self.xs[0], self.ys[0], self.xs[self.xs.len() - 1], self.ys[self.ys.len() - 1])
    }
    pub fn text(&self) -> String {
        self.cells.iter().flat_map(|c| &c.1).flatten().map(Seg::text).collect::<Vec<_>>().join(" ")
    }
}

pub fn rect(r: &Rule) -> Rect {
    let h = r.width / 2.0;
    if r.across { Rect::new(r.from, r.at - h, r.to, r.at + h) } else { Rect::new(r.at - h, r.from, r.at + h, r.to) }
}

#[derive(Clone, Copy)]
struct Edge {
    across: bool,
    at: f64,
    from: f64,
    to: f64,
    rule: Option<usize>,
    area: Option<usize>,
}

fn cluster(mut v: Vec<f64>, tol: f64) -> Vec<f64> {
    v.sort_by(f64::total_cmp);
    let mut out: Vec<(f64, f64, usize)> = Vec::new();
    for x in v {
        match out.last_mut() {
            Some(l) if x - l.0 <= tol => {
                l.1 += x;
                l.2 += 1;
            }
            _ => out.push((x, x, 1)),
        }
    }
    out.into_iter().map(|(_, s, n)| s / n as f64).collect()
}

fn root(g: &mut [usize], mut i: usize) -> usize {
    while g[i] != i {
        g[i] = g[g[i]];
        i = g[i];
    }
    i
}

const NEAR: f64 = 2.5;

fn center(l: &Letter) -> Point {
    Point::new((l.x0 + l.x1) / 2.0, l.y - 0.3 * l.size)
}

/// Takes the tables out of the lines, the areas and the letters.
pub fn find(rules: &mut Vec<Rule>, areas: &mut Vec<Area>, letters: &mut Vec<Letter>, s: &Sheet) -> Vec<Raw> {
    let mut out = Vec::new();
    if rules.len() + areas.len() > 5000 {
        return out;
    }
    let mut edges: Vec<Edge> = rules.iter().enumerate().map(|(i, r)| Edge { across: r.across, at: r.at, from: r.from, to: r.to, rule: Some(i), area: None }).collect();
    let page = s.w * s.h;
    for (i, a) in areas.iter().enumerate() {
        let holds = areas.iter().enumerate().any(|(j, b)| i != j && a.r.inflate(0.5, 0.5).contains_rect(b.r) && b.r.area() < 0.9 * a.r.area() && b.r.height() > 5.0 && b.r.width() > 12.0);
        if a.r.area() > 0.4 * page || holds || a.r.height() < 6.0 || a.r.width() < 6.0 || a.alpha < 0.9 {
            continue;
        }
        for (across, at, from, to) in [(true, a.r.y0, a.r.x0, a.r.x1), (true, a.r.y1, a.r.x0, a.r.x1), (false, a.r.x0, a.r.y0, a.r.y1), (false, a.r.x1, a.r.y0, a.r.y1)] {
            edges.push(Edge { across, at, from, to, rule: None, area: Some(i) });
        }
    }
    // Lines that touch belong to the same table.
    let n = edges.len();
    let mut group: Vec<usize> = (0..n).collect();
    for i in 0..n {
        for j in i + 1..n {
            let (a, b) = (edges[i], edges[j]);
            let touch = if a.across != b.across {
                a.at >= b.from - NEAR && a.at <= b.to + NEAR && b.at >= a.from - NEAR && b.at <= a.to + NEAR
            } else {
                (a.at - b.at).abs() < 1.5 && a.from <= b.to + NEAR && b.from <= a.to + NEAR
            };
            if touch {
                let (x, y) = (root(&mut group, i), root(&mut group, j));
                group[x] = y;
            }
        }
    }
    let mut sets: HashMap<usize, Vec<Edge>> = HashMap::new();
    for (i, e) in edges.iter().enumerate() {
        let r = root(&mut group, i);
        sets.entry(r).or_default().push(*e);
    }
    let mut sets: Vec<_> = sets.into_values().collect();
    sets.sort_by(|a, b| a[0].at.total_cmp(&b[0].at).then(a[0].from.total_cmp(&b[0].from)));
    let mut used_rules = vec![false; rules.len()];
    let mut used_areas = vec![false; areas.len()];
    for set in sets {
        let mut ys: Vec<f64> = set.iter().filter(|e| e.across).map(|e| e.at).collect();
        let mut xs: Vec<f64> = set.iter().filter(|e| !e.across).map(|e| e.at).collect();
        if ys.is_empty() || xs.is_empty() {
            continue;
        }
        // Tables open on their sides.
        let ends = |across: bool| {
            let it = set.iter().filter(|e| e.across == across);
            (it.clone().map(|e| e.from).fold(f64::MAX, f64::min), it.map(|e| e.to).fold(f64::MIN, f64::max))
        };
        let near = |v: &Vec<f64>, x: f64| v.iter().any(|y| (x - y).abs() < 3.0);
        for x in [ends(true).0, ends(true).1] {
            if !near(&xs, x) {
                xs.push(x);
            }
        }
        for y in [ends(false).0, ends(false).1] {
            if !near(&ys, y) {
                ys.push(y);
            }
        }
        let (xs, ys) = (cluster(xs, 2.5), cluster(ys, 2.5));
        if xs.len() < 2 || ys.len() < 2 || (xs.len() - 1) * (ys.len() - 1) < 2 {
            continue;
        }
        let (rn, cn) = (ys.len() - 1, xs.len() - 1);
        let area = Rect::new(xs[0], ys[0], xs[cn], ys[rn]);
        if area.width() < 20.0 || area.height() < 8.0 || rn * cn > 6000 || cn > 60 {
            continue;
        }
        // A drawing on the lines: a chart, not a table.
        let drawn = s.rest.iter().any(|(r, _)| {
            let i = r.intersect(area);
            i.width() > 0.0 && i.height() > 0.0 && i.area() > 0.25 * area.area()
        });
        if drawn {
            continue;
        }
        let edge = |across: bool, at: f64, from: f64, to: f64| -> Option<Option<Border>> {
            let mid = (from + to) / 2.0;
            let mut hit = None;
            for e in &set {
                if e.across == across && (e.at - at).abs() < 3.0 && e.from <= mid && e.to >= mid {
                    match e.rule {
                        Some(i) => {
                            let r = &rules[i];
                            return Some(Some(Border { width: r.width, color: r.color, dashed: r.dashed }));
                        }
                        None => hit = Some(None),
                    }
                }
            }
            hit
        };
        let mut done = vec![vec![false; cn]; rn];
        let mut cells: Vec<(Frame, Vec<Letter>)> = Vec::new();
        for y in 0..rn {
            for x in 0..cn {
                if done[y][x] {
                    continue;
                }
                let mut cs = 1;
                while x + cs < cn && !done[y][x + cs] && edge(false, xs[x + cs], ys[y], ys[y + 1]).is_none() {
                    cs += 1;
                }
                let mut rs = 1;
                while y + rs < rn && (x..x + cs).all(|i| !done[y + rs][i] && edge(true, ys[y + rs], xs[i], xs[i + 1]).is_none()) && (x + 1..x + cs).all(|i| edge(false, xs[i], ys[y + rs], ys[y + rs + 1]).is_none()) {
                    rs += 1;
                }
                for r in &mut done[y..y + rs] {
                    r[x..x + cs].fill(true);
                }
                let b = Rect::new(xs[x], ys[y], xs[x + cs], ys[y + rs]);
                // The last colour laid over the middle of the cell.
                let mid = b.center();
                let fill = areas.iter().enumerate().filter(|(_, a)| a.r.contains(mid) && a.r.area() < 0.5 * page && a.r.intersect(b).area() > 0.8 * b.area()).max_by_key(|(_, a)| a.op);
                let half = |i: usize, v: &Vec<f64>| (v[i] + v[i + 1]) / 2.0;
                let side = |across: bool, at: f64, m: f64| edge(across, at, m, m).flatten();
                let borders = [
                    side(true, b.y0, half(x, &xs)),
                    side(false, b.x0, half(y, &ys)),
                    side(true, b.y1, half(x, &xs)),
                    side(false, b.x1, half(y, &ys)),
                ];
                let (inside, rest): (Vec<Letter>, Vec<Letter>) = letters.drain(..).partition(|c| b.contains(center(c)));
                *letters = rest;
                cells.push((Frame { x, y, cols: cs, rows: rs, fill: fill.map(|f| f.1.color), borders }, inside));
            }
        }
        let texts = cells.iter().filter(|c| c.1.iter().any(|l| !l.text.trim().is_empty())).count();
        let lined = set.iter().filter(|e| e.rule.is_some()).count();
        if texts < 2 && (cells.len() < 4 || lined < 4) || cells.len() < 2 {
            letters.extend(cells.into_iter().flat_map(|c| c.1));
            continue;
        }
        for e in &set {
            if let Some(i) = e.rule {
                used_rules[i] = true;
            }
        }
        for (i, a) in areas.iter().enumerate() {
            let part = a.r.intersect(area);
            if part.width() > 0.0 && part.height() > 0.0 && part.area() > 0.9 * a.r.area() && set.iter().any(|e| e.area == Some(i)) {
                used_areas[i] = true;
            }
        }
        let cells = cells.into_iter().map(|(c, l)| (c, blocks::rows(&l))).collect();
        out.push(Raw { xs, ys, cells });
    }
    let mut i = 0;
    let mut left: Vec<Rule> = Vec::new();
    rules.retain(|r| {
        i += 1;
        if !used_rules[i - 1] {
            left.push(*r);
        }
        !used_rules[i - 1]
    });
    let mut i = 0;
    areas.retain(|_| {
        i += 1;
        !used_areas[i - 1]
    });
    between_lines(rules, letters, &mut out);
    out
}

/// Columns of text between horizontal lines of the same width.
fn between_lines(rules: &mut Vec<Rule>, letters: &mut Vec<Letter>, out: &mut Vec<Raw>) {
    let mut across: Vec<Rule> = rules.iter().filter(|r| r.across && r.to - r.from > 60.0).copied().collect();
    across.sort_by(|a, b| a.at.total_cmp(&b.at));
    let mut seen: Vec<u32> = Vec::new();
    let mut i = 0;
    while i < across.len() {
        let a = across[i];
        let set: Vec<Rule> = across[i..].iter().filter(|b| (b.from - a.from).abs() < 2.0 && (b.to - a.to).abs() < 2.0 && !seen.contains(&b.op)).copied().collect();
        i += 1;
        if seen.contains(&a.op) || set.len() < 2 {
            continue;
        }
        let (top, bottom) = (set[0].at, set[set.len() - 1].at);
        let area = Rect::new(a.from - 1.0, top, a.to + 1.0, bottom);
        let inside: Vec<Letter> = letters.iter().filter(|l| area.contains(center(l))).cloned().collect();
        let rows = blocks::rows(&inside);
        if rows.len() < 2 || rows.iter().filter(|r| r.len() >= 2).count() * 10 < rows.len() * 7 {
            continue;
        }
        // Rows closer than two lines on each side of every rule, or the lines are only separators.
        let tall = rows.windows(2).map(|w| w[1][0].y - w[0][0].y).fold(0.0, f64::max);
        if tall > 4.0 * rows[0][0].size {
            continue;
        }
        let Some(xs) = columns(&rows, (a.from, a.to)) else { continue };
        let mut ys = vec![top];
        for w in rows.windows(2) {
            let (u, v) = (w[0][0].y + 0.25 * w[0][0].size, w[1][0].y - 0.85 * w[1][0].size);
            let line = set.iter().find(|r| r.at > w[0][0].y - 1.0 && r.at < w[1][0].y);
            ys.push(line.map_or((u + v) / 2.0, |r| r.at));
        }
        ys.push(bottom);
        let line = |y: f64| set.iter().find(|r| (r.at - y).abs() < 0.5).map(|r| Border { width: r.width, color: r.color, dashed: r.dashed });
        let mut cells = Vec::new();
        for (y, row) in rows.into_iter().enumerate() {
            let mut x = 0;
            let mut segs = row.into_iter().peekable();
            while x + 1 < xs.len() {
                let mut mine = Vec::new();
                let mut cols = 1;
                while let Some(s) = segs.next_if(|s| s.x0 < xs[x + cols]) {
                    while x + cols + 1 < xs.len() && s.x1 > xs[x + cols] + 0.5 {
                        cols += 1;
                    }
                    mine.push(s);
                }
                let borders = [line(ys[y]), None, line(ys[y + 1]), None];
                let rows = if mine.is_empty() { Vec::new() } else { vec![mine] };
                cells.push((Frame { x, y, cols, rows: 1, borders, fill: None }, rows));
                x += cols;
            }
        }
        seen.extend(set.iter().map(|r| r.op));
        letters.retain(|l| !area.contains(center(l)));
        out.push(Raw { xs, ys, cells });
    }
    rules.retain(|r| !seen.contains(&r.op));
}

/// The columns that the pieces of the rows form.
fn columns(rows: &[Vec<Seg>], within: (f64, f64)) -> Option<Vec<f64>> {
    let most = rows.iter().map(Vec::len).max()?;
    // Titles over several columns are left out.
    let mut iv: Vec<(f64, f64)> = rows.iter().filter(|r| r.len() * 2 > most).flatten().map(|s| (s.x0, s.x1)).collect();
    iv.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut xs = vec![within.0];
    let mut end = iv.first()?.1;
    for (a, b) in iv {
        if a - end > 4.0 {
            xs.push((a + end) / 2.0);
        }
        end = end.max(b);
    }
    xs.push(within.1);
    (xs.len() > 2 && xs.windows(2).all(|w| w[1] - w[0] > 4.0)).then_some(xs)
}

/// Lays the text of the cells.
pub fn fill(raw: Raw, mk: &mut Maker<'_>) -> Grid {
    let Raw { xs, ys, cells } = raw;
    let mut pad = (6.0f64, 6.0f64);
    for (c, rows) in &cells {
        for s in rows.iter().flatten() {
            pad.0 = pad.0.min(s.x0 - xs[c.x]);
            pad.1 = pad.1.min(xs[c.x + c.cols] - s.x1);
        }
    }
    let pad = (pad.0.max(0.0), pad.1.max(0.0).min(pad.0.max(0.0)));
    // A row starts at the upper side of its line.
    let mut thick = vec![0f64; ys.len()];
    for (c, _) in &cells {
        for (i, b) in [(c.y, c.borders[0]), (c.y + c.rows, c.borders[2])] {
            thick[i] = thick[i].max(b.map_or(0.0, |b| b.width));
        }
    }
    let tops: Vec<f64> = ys.iter().zip(&thick).map(|(y, t)| y - t / 2.0).collect();
    let mut out = Grid {
        x: xs[0],
        y: tops[0],
        widths: xs.windows(2).map(|w| w[1] - w[0]).collect(),
        heights: tops.windows(2).map(|w| w[1] - w[0]).collect(),
        cells: Vec::new(),
        pad,
    };
    for (c, rows) in cells {
        let mut at = tops[c.y] + thick[c.y];
        let mut blocks = blocks::cell(rows, (xs[c.x] + pad.0, xs[c.x + c.cols] - pad.1), &mut at, mk);
        // Text a little too high for its row must not push the others down.
        let over = at - tops[c.y + c.rows];
        if over > 0.0 && let Some(Block::Para(p)) = blocks.first_mut() {
            let cut = p.before.min(over + 0.05);
            p.before -= cut;
            let over = over - cut;
            // Lines closer than their font wants, when nothing else is left.
            if over > 0.0 && blocks.len() == 1 && let Some(Block::Para(p)) = blocks.first_mut() {
                let h = at - tops[c.y] - thick[c.y] - cut;
                if let blocks::Pitch::Times(k) = p.pitch {
                    p.pitch = blocks::Pitch::Times((k * (h - over) / h).max(0.6 * k));
                }
            }
        }
        out.cells.push(Cell { x: c.x, y: c.y, cols: c.cols, rows: c.rows, fill: c.fill, borders: c.borders, blocks });
    }
    out
}
