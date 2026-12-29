//! The line of a shape: its pen, its dashes and its arrowheads.

use super::theme::{Filling, Palette, emu, share};
use crate::doc::xml::{attr, child, elements};
use crate::word::layout::Op;
use crate::word::model::{Cap, Join, Outline, Paint, Pencil, Seg};
use roxmltree::Node;
use std::rc::Rc;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Tip {
    Triangle,
    /// A triangle with a notch.
    Stealth,
    /// Two strokes.
    Arrow,
    Diamond,
    Oval,
}

/// An arrowhead, with its width and its length in widths of the line.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Head {
    pub tip: Tip,
    pub wide: f32,
    pub long: f32,
}

#[derive(Clone, Debug)]
pub struct Edge {
    pub pen: Rc<Pencil>,
    /// At the start and at the end.
    pub heads: [Option<Head>; 2],
}

/// The line that a shape states, and the one of its style.
pub type Stated<'a> = (Option<Node<'a, 'a>>, Option<Node<'a, 'a>>);

/// Finds each property of a line in the shape, then in its style, then in what it stands for.
pub fn line(palette: &Palette, stated: &[Stated]) -> Option<Edge> {
    let mut list: Vec<(Node, Palette)> = Vec::new();
    for (ln, style) in stated {
        list.extend(ln.map(|l| (l, palette.clone())));
        if let Some(s) = style {
            let idx = attr(*s, "idx").and_then(|i| i.parse::<usize>().ok()).unwrap_or(0);
            match idx.checked_sub(1).map(|i| palette.theme.and_then(|t| t.lines.get(i))) {
                Some(Some(l)) => list.push((*l, Palette { given: palette.inside(*s), ..palette.clone() })),
                // The style without a line has the last word.
                None => break,
                _ => {}
            }
        }
    }
    let paint = list.iter().find_map(|(l, p)| match p.filling(*l, None)? {
        Filling::Paint(p) => Some(Some(p)),
        Filling::Nothing => Some(None),
        Filling::Picture(_) => None,
    })??;
    let clear = match &paint {
        Paint::Flat(_, a) => *a <= 0.0,
        Paint::Blend(_, s) | Paint::Round(_, s) => s.iter().all(|s| s.2 <= 0.0),
    };
    if clear {
        return None;
    }
    let get = |k: &str| list.iter().find_map(|(l, _)| attr(*l, k));
    let width = emu(get("w")).unwrap_or(0.75).clamp(0.1, 200.0);
    let cap = match get("cap") {
        Some("rnd") => Cap::Round,
        Some("sq") => Cap::Square,
        _ => Cap::Flat,
    };
    let part = |f: fn(&str) -> bool| list.iter().find_map(|(l, _)| elements(*l).find(|n| f(n.tag_name().name())));
    let mut dash = part(|n| matches!(n, "prstDash" | "custDash")).map(dashes).unwrap_or_default();
    // The ends of a dash stand out of it.
    if cap != Cap::Flat {
        for (i, d) in dash.iter_mut().enumerate() {
            *d = if i % 2 == 0 { (*d - 1.0).max(0.01) } else { *d + 1.0 };
        }
    }
    dash.iter_mut().for_each(|d| *d *= width);
    let join = match part(|n| matches!(n, "round" | "bevel" | "miter")).map(|n| n.tag_name().name()) {
        Some("miter") => Join::Miter,
        Some("bevel") => Join::Bevel,
        _ => Join::Round,
    };
    let head = |k: &str| list.iter().find_map(|(l, _)| child(*l, k)).and_then(head);
    Some(Edge { heads: [head("headEnd"), head("tailEnd")], pen: Rc::new(Pencil { width, paint, dash, cap, join }) })
}

/// The dashes and the gaps between them, in widths of the line.
fn dashes(n: Node) -> Vec<f32> {
    if n.tag_name().name() == "custDash" {
        let list: Vec<f32> = elements(n).take(16).flat_map(|d| ["d", "sp"].map(|k| share(attr(d, k)).unwrap_or(1.0).clamp(0.0, 1000.0))).collect();
        return if list.iter().sum::<f32>() > 0.1 { list } else { Vec::new() };
    }
    let list: &[f32] = match attr(n, "val").unwrap_or("solid") {
        "dot" => &[1.0, 3.0],
        "dash" => &[4.0, 3.0],
        "lgDash" => &[8.0, 3.0],
        "dashDot" => &[4.0, 3.0, 1.0, 3.0],
        "lgDashDot" => &[8.0, 3.0, 1.0, 3.0],
        "lgDashDotDot" => &[8.0, 3.0, 1.0, 3.0, 1.0, 3.0],
        "sysDash" => &[3.0, 1.0],
        "sysDot" => &[1.0, 1.0],
        "sysDashDot" => &[3.0, 1.0, 1.0, 1.0],
        "sysDashDotDot" => &[3.0, 1.0, 1.0, 1.0, 1.0, 1.0],
        _ => &[],
    };
    list.to_vec()
}

fn head(n: Node) -> Option<Head> {
    let tip = match attr(n, "type")? {
        "triangle" => Tip::Triangle,
        "stealth" => Tip::Stealth,
        "arrow" => Tip::Arrow,
        "diamond" => Tip::Diamond,
        "oval" => Tip::Oval,
        _ => return None,
    };
    let size = |k: &str| match (attr(n, k), tip) {
        (Some("sm"), Tip::Arrow) => 2.5,
        (Some("lg"), Tip::Arrow) => 5.0,
        (_, Tip::Arrow) => 3.5,
        (Some("sm"), _) => 2.0,
        (Some("lg"), _) => 5.0,
        _ => 3.0,
    };
    Some(Head { tip, wide: size("w"), long: size("len") })
}

/// Draws the line of an outline from its top left corner, w and h being its size.
pub fn trace(outline: &Rc<Outline>, line: &Edge, [x, y, w, h]: [f32; 4], out: &mut Vec<Op>) {
    let pen = &line.pen;
    let mut path = outline.clone();
    let mut tips = Vec::new();
    for (at_start, head) in [(true, line.heads[0]), (false, line.heads[1])] {
        let Some(head) = head else { continue };
        // Under two points, arrowheads stop getting smaller.
        let unit = pen.width.max(2.0);
        let (long, half) = (head.long * unit, head.wide * unit / 2.0);
        let Some((end, from)) = back(outline, at_start, long) else { continue };
        let (dx, dy) = (end.0 - from.0, end.1 - from.1);
        let len = (dx * dx + dy * dy).sqrt();
        if len < 0.01 {
            continue;
        }
        let (dx, dy) = (dx / len, dy / len);
        // Along the line towards its end, then across it.
        let at = |a: f32, b: f32| (end.0 + dx * a - dy * b, end.1 + dy * a + dx * b);
        let fill = |o: Outline| Op::Shape { outline: Rc::new(o), x, y, w, h, fill: Some(Rc::new(Paint::Flat(ink(&pen.paint, at_start).0, ink(&pen.paint, at_start).1))), line: None, heads: (false, false) };
        let cut = match head.tip {
            Tip::Triangle => {
                tips.push(fill(polygon(&[at(0.0, 0.0), at(-long, half), at(-long, -half)], true)));
                long * 0.9
            }
            Tip::Stealth => {
                tips.push(fill(polygon(&[at(0.0, 0.0), at(-long, half), at(-long * 0.6, 0.0), at(-long, -half)], true)));
                long * 0.55
            }
            Tip::Arrow => {
                // The point of the two strokes stands out of where they meet.
                let out = (pen.width / 2.0 * (long * long + half * half).sqrt() / half).min(long * 0.6);
                let strokes = polygon(&[at(-long, half), at(-out, 0.0), at(-long, -half)], false);
                let own = Pencil { dash: Vec::new(), join: Join::Miter, ..(**pen).clone() };
                tips.push(Op::Trace { outline: Rc::new(strokes), x, y, w, h, pen: Rc::new(own) });
                out
            }
            Tip::Diamond => {
                let l = long / 2.0;
                tips.push(fill(polygon(&[at(l, 0.0), at(0.0, half), at(-l, 0.0), at(0.0, -half)], true)));
                0.0
            }
            Tip::Oval => {
                let (l, k) = (long / 2.0, 0.552_285);
                let c = |a: (f32, f32), b: (f32, f32), c: (f32, f32)| Seg::Curve([a.0, a.1, b.0, b.1, c.0, c.1]);
                let segs = vec![
                    Seg::Move(at(l, 0.0).0, at(l, 0.0).1),
                    c(at(l, half * k), at(l * k, half), at(0.0, half)),
                    c(at(-l * k, half), at(-l, half * k), at(-l, 0.0)),
                    c(at(-l, -half * k), at(-l * k, -half), at(0.0, -half)),
                    c(at(l * k, -half), at(l, -half * k), at(l, 0.0)),
                    Seg::Close,
                ];
                tips.push(fill(Outline { segs, ..Default::default() }));
                0.0
            }
        };
        if cut > 0.0 {
            path = Rc::new(shorter(&path, at_start, cut));
        }
    }
    out.push(Op::Trace { outline: path, x, y, w, h, pen: pen.clone() });
    out.extend(tips);
}

/// The colour of a line at one of its ends.
fn ink(p: &Paint, first: bool) -> ([u8; 3], f32) {
    match p {
        Paint::Flat(c, a) => (*c, *a),
        Paint::Blend(_, s) | Paint::Round(_, s) => {
            let s = if first { s.first() } else { s.last() };
            s.map_or(([0; 3], 1.0), |s| (s.1, s.2))
        }
    }
}

fn polygon(p: &[(f32, f32)], closed: bool) -> Outline {
    let mut segs: Vec<Seg> = p.iter().enumerate().map(|(i, p)| if i == 0 { Seg::Move(p.0, p.1) } else { Seg::Line(p.0, p.1) }).collect();
    if closed {
        segs.push(Seg::Close);
    }
    Outline { segs, open: !closed, rect: false }
}

/// The same line, drawn from its other end.
fn reversed(o: &Outline) -> Outline {
    let mut points = Vec::new();
    for s in &o.segs {
        match *s {
            Seg::Move(x, y) | Seg::Line(x, y) => points.push(((x, y), None)),
            Seg::Curve(c) => points.push(((c[4], c[5]), Some((c[0], c[1], c[2], c[3])))),
            Seg::Close => {}
        }
    }
    let mut segs = Vec::new();
    for i in (0..points.len()).rev() {
        let (x, y) = points[i].0;
        match points.get(i + 1).and_then(|p| p.1) {
            _ if segs.is_empty() => segs.push(Seg::Move(x, y)),
            Some((a, b, c, d)) => segs.push(Seg::Curve([c, d, a, b, x, y])),
            None => segs.push(Seg::Line(x, y)),
        }
    }
    Outline { segs, ..o.clone() }
}

/// A line in one piece, with two ends.
fn single(o: &Outline) -> bool {
    o.segs.len() > 1 && matches!(o.segs[0], Seg::Move(..)) && !o.segs[1..].iter().any(|s| matches!(s, Seg::Move(..) | Seg::Close))
}

fn point(s: &Seg) -> (f32, f32) {
    match *s {
        Seg::Move(x, y) | Seg::Line(x, y) => (x, y),
        Seg::Curve(c) => (c[4], c[5]),
        Seg::Close => (0.0, 0.0),
    }
}

/// An end of a line, and the place at some distance before it.
fn back(o: &Outline, first: bool, far: f32) -> Option<((f32, f32), (f32, f32))> {
    if !single(o) {
        return None;
    }
    let turned;
    let o = if first {
        turned = reversed(o);
        &turned
    } else {
        o
    };
    let end = point(o.segs.last()?);
    Some((end, point(shorter(o, false, far).segs.last()?)))
}

/// The line without what stands near one of its ends.
fn shorter(o: &Outline, first: bool, far: f32) -> Outline {
    if first {
        return reversed(&shorter(&reversed(o), false, far));
    }
    let mut o = o.clone();
    let Some(end) = o.segs.last().map(point) else { return o };
    let away = |p: (f32, f32)| ((p.0 - end.0).powi(2) + (p.1 - end.1).powi(2)).sqrt();
    // Pieces too short to hold the head go away.
    while o.segs.len() > 2 && away(point(&o.segs[o.segs.len() - 2])) < far {
        o.segs.pop();
    }
    let n = o.segs.len();
    if n < 2 {
        return o;
    }
    let from = point(&o.segs[n - 2]);
    // The last piece, up to a part of it.
    let piece = |t: f32| match o.segs[n - 1] {
        Seg::Curve(c) => {
            let mix = |a: (f32, f32), b: (f32, f32)| (a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t);
            let (p, q, r) = (mix(from, (c[0], c[1])), mix((c[0], c[1]), (c[2], c[3])), mix((c[2], c[3]), (c[4], c[5])));
            let (u, v) = (mix(p, q), mix(q, r));
            let e = mix(u, v);
            Seg::Curve([p.0, p.1, u.0, u.1, e.0, e.1])
        }
        ref s => {
            let e = point(s);
            Seg::Line(from.0 + (e.0 - from.0) * t, from.1 + (e.1 - from.1) * t)
        }
    };
    let (mut low, mut high) = (0.02, 1.0);
    for _ in 0..24 {
        let t = (low + high) / 2.0;
        if away(point(&piece(t))) > far { low = t } else { high = t }
    }
    let last = piece(low);
    o.segs[n - 1] = last;
    o
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_line_loses_the_room_of_its_head() {
        let o = Outline { segs: vec![Seg::Move(0.0, 0.0), Seg::Line(100.0, 0.0), Seg::Line(100.0, 3.0)], open: true, rect: false };
        let cut = shorter(&o, false, 9.0);
        assert_eq!(cut.segs.len(), 2, "a last piece shorter than the head goes away");
        assert!((point(&cut.segs[1]).0 - 91.5).abs() < 0.1, "{:?}", cut.segs);
        let cut = shorter(&o, true, 9.0);
        assert!((point(&cut.segs[0]).0 - 9.0).abs() < 0.1 && cut.segs.len() == 3, "{:?}", cut.segs);
        let bow = Outline { segs: vec![Seg::Move(0.0, 0.0), Seg::Curve([50.0, 0.0, 100.0, 50.0, 100.0, 100.0])], open: true, rect: false };
        let ((x, y), from) = back(&bow, false, 10.0).unwrap();
        assert!((x, y) == (100.0, 100.0) && (from.1 - 90.0).abs() < 0.2, "{from:?}");
        assert_eq!(reversed(&reversed(&bow)), bow);
    }
}
