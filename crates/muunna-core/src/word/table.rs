//! Tables: widths, heights, borders and breaks between pages.

use super::layout::{Cut, Flow, Op, Strip, moved};
use super::model::*;
use std::rc::Rc;

struct CellBox<'d> {
    cell: &'d Cell,
    /// First grid column and the one after the last.
    from: usize,
    to: usize,
    strip: Strip,
    margins: [f32; 4],
    /// Last row it covers.
    last: usize,
    /// Lines already placed on the pages before.
    done: usize,
}

struct RowBox<'d> {
    cells: Vec<CellBox<'d>>,
    h: f32,
    /// Room taken by the line above.
    line: f32,
    min: f32,
    exact: bool,
}

struct Grid<'d> {
    table: &'d Table,
    /// Left side of each column, and the right side of the last one.
    xs: Vec<f32>,
    rows: Vec<RowBox<'d>>,
}

impl<'d> Grid<'d> {
    /// Borders that apply to a row when its cells state none.
    fn edges(&self, row: usize) -> &[Edge; 6] {
        let t = self.table;
        t.rows.get(row).and_then(|r| r.borders.as_ref()).unwrap_or(&t.borders)
    }

    fn cell(&self, row: usize, col: usize) -> Option<&CellBox<'d>> {
        self.rows.get(row)?.cells.iter().find(|c| c.from <= col && col < c.to)
    }

    /// The border that shows between two cells: the widest of the two.
    fn choose(a: Option<Border>, b: Option<Border>) -> Option<Border> {
        match (a, b) {
            (Some(a), Some(b)) => Some(if b.width > a.width { b } else { a }),
            (a, b) => a.or(b),
        }
    }

    /// The four borders of a cell that touches no other.
    fn own(&self, c: &CellBox, r: usize) -> [Option<Border>; 4] {
        let edge = [r == 0, c.from == 0, r + 1 == self.rows.len(), c.to + 1 == self.xs.len()];
        std::array::from_fn(|i| c.cell.borders[i].unwrap_or_else(|| if edge[i] { None } else { self.edges(r)[if i % 2 == 0 { 4 } else { 5 }].flatten() }))
    }

    /// The line above row `row` (or under the last one) over a grid column.
    fn across(&self, row: usize, col: usize) -> Option<Border> {
        let t = self.table;
        if t.spacing > 0.0 {
            // Only the table has lines there; the cells draw their own.
            return if row == 0 { t.borders[0].flatten() } else if row == self.rows.len() { t.borders[2].flatten() } else { None };
        }
        let n = self.rows.len();
        let default = |r: usize, edge: bool, i: usize| self.edges(r)[if edge { i } else { 4 }].flatten();
        let up = row.checked_sub(1).and_then(|r| self.cell(r, col));
        let down = self.cell(row, col);
        if let Some(d) = down
            && d.cell.merge == Merge::Continue
            && row > 0
            && up.is_some()
        {
            return None;
        }
        let a = up.and_then(|c| {
            // A merged cell ends with the border of its first or its last part.
            let stated = c.cell.borders[2].or_else(|| self.origin(row - 1, col).and_then(|c| c.cell.borders[2]));
            stated.unwrap_or_else(|| default(row - 1, row == n, 2))
        });
        let b = down.and_then(|c| c.cell.borders[0].unwrap_or_else(|| default(row, row == 0, 0)));
        Self::choose(a, b)
    }

    fn origin(&self, row: usize, col: usize) -> Option<&CellBox<'d>> {
        let mut r = row;
        while self.cell(r, col)?.cell.merge == Merge::Continue && r > 0 {
            r -= 1;
        }
        self.cell(r, col)
    }

    /// The line on the left of a grid column in a row.
    fn down(&self, row: usize, col: usize) -> Option<Border> {
        let t = self.table;
        if t.spacing > 0.0 {
            return if col == 0 { t.borders[1].flatten() } else if col + 1 == self.xs.len() { t.borders[3].flatten() } else { None };
        }
        let left = col.checked_sub(1).and_then(|c| self.cell(row, c));
        let right = self.cell(row, col);
        if let (Some(a), Some(b)) = (left, right)
            && a.from == b.from
        {
            return None;
        }
        let a = left.and_then(|c| c.cell.borders[3].unwrap_or_else(|| self.edges(row)[if right.is_none() { 3 } else { 5 }].flatten()));
        let b = right.and_then(|c| c.cell.borders[1].unwrap_or_else(|| self.edges(row)[if left.is_none() { 1 } else { 5 }].flatten()));
        Self::choose(a, b)
    }

    fn line(&self, row: usize) -> f32 {
        (0..self.xs.len() - 1).filter_map(|c| self.across(row, c)).map(|b| b.width).fold(0.0, f32::max)
    }

    fn draw_across(&self, row: usize, x: f32, y: f32, out: &mut Vec<Op>) {
        let mut run: Option<(f32, f32, Border)> = None;
        let mut flush = |r: Option<(f32, f32, Border)>| {
            if let Some((a, b, e)) = r {
                let h = e.width / 2.0;
                out.push(Op::Line { a: (x + a - h, y + h), b: (x + b + h, y + h), width: e.width, color: e.color, kind: e.kind });
            }
        };
        for c in 0..self.xs.len() - 1 {
            let e = self.across(row, c);
            match (&mut run, e) {
                (Some((_, b, k)), Some(e)) if *k == e => *b = self.xs[c + 1],
                (_, e) => {
                    flush(run.take());
                    run = e.map(|e| (self.xs[c], self.xs[c + 1], e));
                }
            }
        }
        flush(run);
    }

    fn draw_down(&self, row: usize, x: f32, y0: f32, y1: f32, out: &mut Vec<Op>) {
        for c in 0..self.xs.len() {
            if let Some(e) = self.down(row, c) {
                out.push(Op::Line { a: (x + self.xs[c], y0), b: (x + self.xs[c], y1), width: e.width, color: e.color, kind: e.kind });
            }
        }
    }
}

fn widths(t: &Table) -> Vec<f32> {
    let n = t.rows.iter().map(|r| r.skip + r.cells.iter().map(|c| c.span).sum::<usize>()).max().unwrap_or(0).max(1);
    let mut w = t.grid.clone();
    w.truncate(n.max(t.grid.len()));
    w.resize(n.max(w.len()), 0.0);
    if w.iter().any(|w| *w < 0.5) {
        for r in &t.rows {
            let mut x = r.skip;
            for c in &r.cells {
                if c.span == 1 && w[x] < 0.5 {
                    w[x] = c.width.unwrap_or(0.0);
                }
                x += c.span;
            }
        }
        let known: Vec<f32> = w.iter().copied().filter(|w| *w >= 0.5).collect();
        let mean = if known.is_empty() { 72.0 } else { known.iter().sum::<f32>() / known.len() as f32 };
        for w in &mut w {
            if *w < 0.5 {
                *w = mean;
            }
        }
    }
    w
}

impl<'e, 'd> Flow<'e, 'd> {
    fn grid(&mut self, t: &'d Table) -> Grid<'d> {
        let mut xs = vec![0.0];
        for w in widths(t) {
            xs.push(xs.last().unwrap() + w);
        }
        let n = xs.len() - 1;
        let total = xs[n];
        let mut g = Grid { table: t, xs, rows: Vec::new() };
        for r in &t.rows {
            let mut x = r.skip.min(n);
            let mut cells = Vec::new();
            for c in &r.cells {
                let (from, to) = (x.min(n - 1), (x + c.span).min(n).max(x.min(n - 1) + 1));
                x += c.span;
                let m: [f32; 4] = std::array::from_fn(|i| c.margins[i].unwrap_or(t.margins[i]));
                let w = (g.xs[to] - g.xs[from] - m[1] - m[3]).max(4.0);
                let strip = if c.merge == Merge::Continue {
                    Strip::default()
                } else if c.turned != 0.0 {
                    // Text that goes up or down: laid out on the height of the row, then turned.
                    let known = match r.height {
                        Some(Line::Exactly(h) | Line::AtLeast(h)) => h - m[0] - m[2],
                        _ => 0.0,
                    };
                    let mut s = Flow::strip(self.eng, &c.items, if known > 20.0 { known } else { 1000.0 }, None);
                    let len = if known > 20.0 { known } else { s.w.min(1000.0) + 1.0 };
                    let room = (w - s.h).max(0.0)
                        * match c.valign {
                            VAlign::Top => 0.0,
                            VAlign::Center => 0.5,
                            VAlign::Bottom => 1.0,
                        };
                    let ops: Vec<Op> = s.ops.iter().map(|o| moved(o, -len / 2.0, room - w / 2.0)).collect();
                    s.ops = vec![Op::Turn { ops: Rc::new(ops), x: w / 2.0, y: len / 2.0, angle: c.turned }];
                    s.cuts = vec![Cut { y0: 0.0, y1: len, ops: 1 }];
                    s.h = len;
                    s
                } else {
                    Flow::cell(self.eng, &c.items, w)
                };
                let (from, to) = if t.rtl { (n - to, n - from) } else { (from, to) };
                cells.push(CellBox { cell: c, from, to, strip, margins: m, last: g.rows.len(), done: 0 });
            }
            let (min, exact) = match r.height {
                Some(Line::Exactly(h)) => (h, true),
                Some(Line::AtLeast(h)) => (h, false),
                _ => (0.0, false),
            };
            g.rows.push(RowBox { cells, h: 0.0, line: 0.0, min, exact });
        }
        if t.rtl {
            let xs: Vec<f32> = g.xs.iter().rev().map(|x| total - x).collect();
            g.xs = xs;
        }
        // Cells over several rows.
        for r in 0..g.rows.len() {
            for c in 0..g.rows[r].cells.len() {
                if g.rows[r].cells[c].cell.merge == Merge::Start {
                    let col = g.rows[r].cells[c].from;
                    let mut last = r;
                    while g.cell(last + 1, col).is_some_and(|c| c.cell.merge == Merge::Continue) {
                        last += 1;
                    }
                    g.rows[r].cells[c].last = last;
                }
            }
        }
        if t.spacing > 0.0 {
            for r in 0..g.rows.len() {
                for i in 0..g.rows[r].cells.len() {
                    let own = g.own(&g.rows[r].cells[i], r);
                    let c = &mut g.rows[r].cells[i];
                    for k in [0, 2] {
                        c.margins[k] += t.spacing + own[k].map_or(0.0, |b| b.width);
                    }
                }
            }
        }
        for r in 0..g.rows.len() {
            g.rows[r].line = g.line(r);
            let row = &g.rows[r];
            let mut h = row.min;
            if !row.exact {
                // All the cells of a row share the largest top margin.
                for c in &row.cells {
                    if c.last == r {
                        h = h.max(row.line + c.strip.h + c.margins[0] + c.margins[2]);
                    }
                }
                for (k, above) in g.rows[..r].iter().enumerate() {
                    for c in above.cells.iter().filter(|c| c.last == r) {
                        let have: f32 = g.rows[k..r].iter().map(|r| r.h).sum();
                        h = h.max(above.line + c.strip.h + c.margins[0] + c.margins[2] - have);
                    }
                }
                if h <= 0.0 {
                    h = 1.0;
                }
            }
            g.rows[r].h = h;
        }
        g
    }

    pub fn first_row(&mut self, t: &'d Table, _w: f32) -> f32 {
        let g = self.grid(t);
        let heads = t.rows.iter().take_while(|r| r.header).count();
        g.rows.iter().take(heads + 1).map(|r| r.h).sum()
    }

    fn table_x(&self, t: &Table, total: f32) -> f32 {
        let (cx, cw) = self.column();
        match t.align {
            Align::Center => cx + (cw - total) / 2.0,
            Align::Right => cx + cw - total,
            _ => {
                let out = if self.eng.doc.compat < 15 { t.margins[3] } else { 0.0 };
                if t.rtl { cx + cw - total - t.indent + out } else { cx + t.indent - out }
            }
        }
    }

    pub fn table(&mut self, t: &'d Table) {
        let mut side = None;
        let mut g = self.grid(t);
        let total = *g.xs.last().unwrap();
        if let Some((x, y, d)) = t.float
            && !self.strip
        {
            let h: f32 = g.rows.iter().map(|r| r.h).sum::<f32>() + g.line(g.rows.len());
            if h < (self.bottom() - self.st.y).max(200.0) {
                let (x, mut y) = self.place(x, y, total, h, self.st.y);
                if let Some(under) = self.blocked(x, y, total, h) {
                    y = under;
                    if y + h > self.bottom() {
                        self.advance(true, false);
                        y = self.st.y;
                    }
                }
                let mut out = Vec::new();
                let mut at = y;
                for r in 0..g.rows.len() {
                    if r == 0 {
                        g.draw_across(0, x, at, &mut out);
                    }
                    self.row(&mut g, r, x, at, None, &mut out);
                    at += g.rows[r].h;
                    g.draw_across(r + 1, x, at, &mut out);
                }
                self.ops().extend(out);
                let wrap = if total + d[1] + d[3] > self.column().1 * 0.85 { Wrap::TopBottom } else { Wrap::Square };
                self.zone(x, y, total, h, d, wrap);
                return;
            }
            // Too tall to float: it starts at its place and goes on over the pages.
            match y {
                Place::At(From::Paragraph | From::Column, v) => self.st.y += v,
                _ => {
                    let at = self.place(x, y, total, h.min(self.height()), self.st.y);
                    if self.st.at_top && at.1 > self.st.y {
                        self.st.y = at.1;
                    }
                }
            }
            side = Some(self.place(x, y, total, h, self.st.y).0);
        }
        if t.rows[0].cells.first().is_some_and(|c| matches!(c.items.first(), Some(Item::Para(p)) if p.fmt.page_before)) && !self.strip && !self.st.at_top {
            self.advance(false, true);
        }
        let heads = t.rows.iter().take_while(|r| r.header).count();
        let mut heads = if heads < t.rows.len() { heads } else { 0 };
        let mut head_h: f32 = g.rows[..heads].iter().map(|r| r.h).sum();
        // Titles that leave no room for the rest are not repeated.
        if !self.strip && head_h + g.rows[heads..].iter().map(|r| r.h).fold(0.0, f32::min) > self.height() * 0.75 {
            heads = 0;
            head_h = 0.0;
        }
        let merged = t.rows.iter().any(|r| r.cells.iter().any(|c| c.merge == Merge::Start));
        let mut fresh = true;
        let mut page = self.st;
        let mut r = 0;
        while r < g.rows.len() {
            let x = side.unwrap_or_else(|| self.table_x(t, total));
            self.grow(x + total);
            let h = g.rows[r].h;
            // Rows whose first paragraph must stay with the next one go together.
            let mut need = h;
            if !self.strip {
                let mut k = r;
                while k + 1 < g.rows.len() && t.rows[k].cells.first().is_some_and(|c| matches!(c.items.first(), Some(Item::Para(p)) if p.fmt.keep_next)) {
                    k += 1;
                    need += g.rows[k].h;
                }
                // The parts of a merged cell are easier to read together.
                if need > (self.height() - head_h) * 0.95 {
                    need = h;
                }
            }
            let keys: Vec<Rc<str>> = g.rows[r].cells.iter().flat_map(|c| c.strip.notes.iter().cloned()).collect();
            let mut notes = self.measure_notes(keys.iter());
            need += notes.iter().map(|n| n.1).sum::<f32>();
            let room = self.bottom() - self.st.y;
            if need > room + 0.05 && !self.strip {
                let last = t.rows[r].whole || g.rows[r].exact || g.rows[r].min > 0.0 && g.rows[r].min >= h - 0.1 || r < heads || g.rows[r].cells.iter().any(|c| c.last > r) || need > h && notes.is_empty();
                if !last && notes.is_empty() && self.split(&mut g, r, x, room, fresh) {
                    self.advance(true, false);
                    fresh = true;
                    if heads > 0 && r >= heads {
                        self.repeat(&mut g, heads, side);
                        fresh = false;
                    }
                    // The rest of the row, now shorter.
                    let row = &mut g.rows[r];
                    row.h = row.cells.iter().map(|c| rest(c) + c.margins[0] + c.margins[2]).fold(0.0, f32::max) + row.line;
                    continue;
                }
                if !self.st.at_top {
                    self.advance(true, false);
                    fresh = true;
                    if heads > 0 && r >= heads {
                        self.repeat(&mut g, heads, side);
                        fresh = false;
                        self.st.at_top = true;
                    }
                    continue;
                }
                if !t.rows[r].whole && self.split(&mut g, r, x, room, fresh) {
                    self.advance(true, false);
                    fresh = true;
                    let row = &mut g.rows[r];
                    row.h = row.cells.iter().map(|c| rest(c) + c.margins[0] + c.margins[2]).fold(0.0, f32::max) + row.line;
                    continue;
                }
            }
            let y = self.st.y;
            let mut out = Vec::new();
            if r > 0 && merged && !page.same_place(&self.st) {
                self.resume(&mut g, r, x, y, &mut out);
            }
            let h = g.rows[r].h;
            self.row(&mut g, r, x, y, None, &mut out);
            if fresh {
                g.draw_across(r, x, y, &mut out);
            }
            g.draw_across(r + 1, x, y + h, &mut out);
            fresh = false;
            self.ops().extend(out);
            page = self.st;
            self.add_notes(std::mem::take(&mut notes));
            self.st.y += h;
            self.st.at_top = false;
            self.st.auto_top = false;
            self.cut(y, y + h);
            r += 1;
        }
        let end = g.line(g.rows.len());
        self.st.y += end;
    }

    fn repeat(&mut self, g: &mut Grid<'d>, heads: usize, side: Option<f32>) {
        let x = side.unwrap_or_else(|| self.table_x(g.table, *g.xs.last().unwrap()));
        for r in 0..heads {
            let y = self.st.y;
            let mut out = Vec::new();
            for c in &mut g.rows[r].cells {
                c.done = 0;
            }
            self.row(g, r, x, y, None, &mut out);
            if r == 0 {
                g.draw_across(0, x, y, &mut out);
            }
            g.draw_across(r + 1, x, y + g.rows[r].h, &mut out);
            self.ops().extend(out);
            self.st.y += g.rows[r].h;
        }
        self.st.at_top = false;
    }

    /// Puts what fits of a row on this page. False when a cell could not even start.
    fn split(&mut self, g: &mut Grid<'d>, r: usize, x: f32, room: f32, fresh: bool) -> bool {
        let line = g.rows[r].line;
        let mut ends = Vec::new();
        let mut more = false;
        for c in &g.rows[r].cells {
            let avail = room - line - c.margins[0] - c.margins[2];
            let base = c.strip.cuts.get(c.done).map_or(0.0, |k| k.y0);
            let n = c.strip.cuts[c.done..].iter().take_while(|k| k.y1 - base <= avail).count();
            if n == 0 && c.done < c.strip.cuts.len() {
                return false;
            }
            more |= n > 0;
            ends.push(c.done + n);
        }
        if !more {
            return false;
        }
        let y = self.st.y;
        let mut out = Vec::new();
        if fresh {
            g.draw_across(r, x, y, &mut out);
        }
        self.row(g, r, x, y, Some((room, &ends)), &mut out);
        g.draw_across(r + 1, x, y + room - 0.5, &mut out);
        self.ops().extend(out);
        for (c, e) in g.rows[r].cells.iter_mut().zip(ends) {
            c.done = e;
        }
        true
    }

    /// Draws a row, or the part of it that ends with the given lines.
    fn row(&mut self, g: &mut Grid<'d>, r: usize, x: f32, y: f32, part: Option<(f32, &[usize])>, out: &mut Vec<Op>) {
        let h = part.map_or(g.rows[r].h, |p| p.0);
        for c in &g.rows[r].cells {
            let shade = if c.cell.merge == Merge::Continue { g.origin(r, c.from).and_then(|c| c.cell.shade) } else { c.cell.shade };
            if let Some(color) = shade {
                // The line above stays visible.
                let (gap, line) = (g.table.spacing, g.rows[r].line);
                out.push(Op::Rect { x: x + g.xs[c.from] + gap, y: y + line + gap, w: g.xs[c.to] - g.xs[c.from] - 2.0 * gap, h: (h - line - 2.0 * gap).max(0.0), color });
            }
        }
        let gap = g.table.spacing;
        if gap > 0.0 {
            for c in &g.rows[r].cells {
                let (x0, x1) = (x + g.xs[c.from] + gap, x + g.xs[c.to] - gap);
                let (y0, y1) = (y + gap, y + h - gap);
                let sides = [((x0, y0), (x1, y0)), ((x0, y0), (x0, y1)), ((x0, y1), (x1, y1)), ((x1, y0), (x1, y1))];
                for ((a, b), e) in sides.into_iter().zip(g.own(c, r)) {
                    if let Some(e) = e {
                        out.push(Op::Line { a, b, width: e.width, color: e.color, kind: e.kind });
                    }
                }
            }
        }
        let mut stops = Vec::new();
        for (i, c) in g.rows[r].cells.iter().enumerate() {
            let cuts = &c.strip.cuts;
            let mut end = part.map_or(cuts.len(), |p| p.1[i]);
            if c.last > r && part.is_none() {
                // A cell over several rows stops with the page.
                let room = self.bottom() - y;
                let mut have = 0.0;
                for row in &g.rows[r..=c.last] {
                    if have + row.h > room + 0.05 {
                        end = cuts.iter().take_while(|k| k.y1 <= have - g.rows[r].line - c.margins[0]).count();
                        break;
                    }
                    have += row.h;
                }
                stops.push((i, end));
            }
            if g.rows[r].exact && c.last == r {
                // What does not fit in a fixed height is not shown.
                end = end.min(cuts.iter().take_while(|k| k.y0 + (k.y1 - k.y0) * 0.6 <= h - c.margins[0]).count());
            }
            let (ops, base) = if c.done == 0 && end == cuts.len() {
                (&c.strip.ops[..], 0.0)
            } else {
                let at = |i: usize| if i == 0 { 0 } else { cuts[i - 1].ops };
                (&c.strip.ops[at(c.done)..if end == cuts.len() { c.strip.ops.len() } else { at(end) }], cuts.get(c.done).map_or(0.0, |k: &Cut| k.y0))
            };
            let full: f32 = if c.last > r { g.rows[r..=c.last].iter().map(|r| r.h).sum() } else { h };
            let room = full - g.rows[r].line - c.margins[0] - c.margins[2] - (c.strip.h - base);
            let dy = match c.cell.valign {
                _ if part.is_some() || c.done > 0 => 0.0,
                VAlign::Top => 0.0,
                VAlign::Center => (room / 2.0).max(0.0),
                VAlign::Bottom => room.max(0.0),
            };
            let (dx, dy) = (x + g.xs[c.from] + c.margins[3], y + g.rows[r].line + c.margins[0] + dy - base);
            out.extend(ops.iter().map(|o| moved(o, dx, dy)));
        }
        g.draw_down(r, x, y, y + h, out);
        for (i, end) in stops {
            g.rows[r].cells[i].done = end;
        }
    }

    /// What is left of the cells that began on the page before, over this row.
    fn resume(&mut self, g: &mut Grid<'d>, r: usize, x: f32, y: f32, out: &mut Vec<Op>) {
        for above in 0..r {
            for i in 0..g.rows[above].cells.len() {
                let c = &g.rows[above].cells[i];
                if c.last < r || c.last == above || c.done >= c.strip.cuts.len() {
                    continue;
                }
                let base = c.strip.cuts[c.done].y0;
                let from = if c.done == 0 { 0 } else { c.strip.cuts[c.done - 1].ops };
                let (dx, dy) = (x + g.xs[c.from] + c.margins[3], y + g.rows[r].line + c.margins[0] - base);
                out.extend(c.strip.ops[from..].iter().map(|o| moved(o, dx, dy)));
                let need = c.strip.h - base + c.margins[0] + c.margins[2] + g.rows[r].line;
                let (last, n) = (c.last, c.strip.cuts.len());
                g.rows[above].cells[i].done = n;
                let have: f32 = g.rows[r..=last].iter().map(|r| r.h).sum();
                if !g.rows[last].exact {
                    g.rows[last].h += (need - have).max(0.0);
                }
            }
        }
    }
}

fn rest(c: &CellBox) -> f32 {
    match c.strip.cuts.get(c.done) {
        Some(k) => c.strip.h - k.y0,
        None => 0.0,
    }
}
