//! Outlines of the shapes of Office: the usual ones and those drawn by hand.

use super::model::{Outline, Seg};
use crate::doc::xml::{attr, child, elements};
use roxmltree::Node;
use std::collections::HashMap;

/// Values named in a shape, worked out from its size.
struct Names(HashMap<String, f32>);

impl Names {
    fn new(w: f32, h: f32) -> Self {
        let s = w.min(h);
        let l = w.max(h);
        let pairs = [
            ("w", w), ("h", h), ("l", 0.0), ("t", 0.0), ("r", w), ("b", h), ("hc", w / 2.0), ("vc", h / 2.0), ("ss", s), ("ls", l),
            ("wd2", w / 2.0), ("wd3", w / 3.0), ("wd4", w / 4.0), ("wd5", w / 5.0), ("wd6", w / 6.0), ("wd8", w / 8.0), ("wd10", w / 10.0), ("wd32", w / 32.0),
            ("hd2", h / 2.0), ("hd3", h / 3.0), ("hd4", h / 4.0), ("hd5", h / 5.0), ("hd6", h / 6.0), ("hd8", h / 8.0),
            ("ssd2", s / 2.0), ("ssd4", s / 4.0), ("ssd6", s / 6.0), ("ssd8", s / 8.0), ("ssd16", s / 16.0), ("ssd32", s / 32.0),
            ("cd2", 10_800_000.0), ("cd4", 5_400_000.0), ("cd8", 2_700_000.0), ("3cd4", 16_200_000.0), ("3cd8", 8_100_000.0), ("5cd8", 13_500_000.0), ("7cd8", 18_900_000.0),
        ];
        Names(pairs.iter().map(|(k, v)| (k.to_string(), *v)).collect())
    }

    fn get(&self, s: &str) -> f32 {
        s.parse().ok().or_else(|| self.0.get(s).copied()).unwrap_or(0.0)
    }

    fn set(&mut self, name: &str, formula: &str) {
        let p: Vec<&str> = formula.split_whitespace().collect();
        let a = |i: usize| p.get(i).map_or(0.0, |s| self.get(s));
        let turn = |v: f32| (v / 60000.0).to_radians();
        let (x, y, z) = (a(1), a(2), a(3));
        let v = match p.first().copied().unwrap_or("val") {
            "*/" => x * y / if z == 0.0 { 1.0 } else { z },
            "+-" => x + y - z,
            "+/" => (x + y) / if z == 0.0 { 1.0 } else { z },
            "?:" => if x > 0.0 { y } else { z },
            "abs" => x.abs(),
            "max" => x.max(y),
            "min" => x.min(y),
            "mod" => (x * x + y * y + z * z).sqrt(),
            "pin" => y.clamp(x.min(z), z.max(x)),
            "sqrt" => x.max(0.0).sqrt(),
            "sin" => x * turn(y).sin(),
            "cos" => x * turn(y).cos(),
            "tan" => x * turn(y).tan(),
            "at2" => y.atan2(x).to_degrees() * 60000.0,
            "cat2" => x * z.atan2(y).cos(),
            "sat2" => x * z.atan2(y).sin(),
            _ => x,
        };
        self.0.insert(name.to_string(), v);
    }
}

#[derive(Default)]
pub struct Path {
    pub out: Outline,
    pub at: (f32, f32),
}

impl Path {
    pub fn go(&mut self, x: f32, y: f32) {
        self.at = (x, y);
        self.out.segs.push(Seg::Move(x, y));
    }
    pub fn to(&mut self, x: f32, y: f32) {
        self.at = (x, y);
        self.out.segs.push(Seg::Line(x, y));
    }
    pub fn curve(&mut self, a: (f32, f32), b: (f32, f32), c: (f32, f32)) {
        self.at = c;
        self.out.segs.push(Seg::Curve([a.0, a.1, b.0, b.1, c.0, c.1]));
    }
    /// An arc of an ellipse that starts where the pen is; angles in degrees.
    pub fn arc(&mut self, rx: f32, ry: f32, start: f32, sweep: f32) {
        // More than two turns is a mistake in the file, and would take all the memory.
        let sweep = sweep.clamp(-720.0, 720.0);
        let n = (sweep.abs() / 90.0).ceil().max(1.0);
        let step = (sweep / n).to_radians();
        let mut a = start.to_radians();
        let (cx, cy) = (self.at.0 - rx * a.cos(), self.at.1 - ry * a.sin());
        let k = 4.0 / 3.0 * (step / 4.0).tan();
        for _ in 0..n as usize {
            let b = a + step;
            let p = |t: f32| (cx + rx * t.cos(), cy + ry * t.sin());
            let ((x0, y0), (x1, y1)) = (p(a), p(b));
            self.curve((x0 - k * rx * a.sin(), y0 + k * ry * a.cos()), (x1 + k * rx * b.sin(), y1 - k * ry * b.cos()), (x1, y1));
            a = b;
        }
    }
    pub fn close(&mut self) {
        self.out.segs.push(Seg::Close);
    }
    pub fn polygon(mut self, p: &[(f32, f32)]) -> Outline {
        self.poly(p);
        self.out
    }
    pub fn poly(&mut self, p: &[(f32, f32)]) {
        for (i, (x, y)) in p.iter().enumerate() {
            if i == 0 { self.go(*x, *y) } else { self.to(*x, *y) }
        }
        self.close();
    }
}

/// A shape drawn point by point.
pub fn custom(n: Node, w: f32, h: f32) -> Option<Outline> {
    let mut all = Outline::default();
    for (o, fill, _) in paths(n, w, h, false) {
        all.segs.extend(o.segs);
        all.open |= fill == Some("none");
    }
    (!all.segs.is_empty()).then_some(all)
}

/// The angle that an ellipse needs so that its point is seen at this one from the middle, in degrees.
pub fn seen(rx: f32, ry: f32, angle: f32) -> f32 {
    let t = angle.to_radians();
    let found = (rx * t.sin()).atan2(ry * t.cos()).to_degrees();
    if found.is_finite() { found + 360.0 * ((angle - found) / 360.0).round() } else { angle }
}

/// The paths of a shape drawn point by point: how each one is filled, and whether it has a line.
/// The angles of its arcs may be those seen from the middle, as in Office.
pub fn paths<'a>(n: Node<'a, '_>, w: f32, h: f32, as_seen: bool) -> Vec<(Outline, Option<&'a str>, bool)> {
    let mut list = Vec::new();
    let mut out = Path::default();
    for p in child(n, "pathLst").iter().flat_map(|l| elements(*l)) {
        let size = |k: &str, d: f32| attr(p, k).and_then(|v| v.parse::<f32>().ok()).filter(|v| *v > 0.0).unwrap_or(d);
        // Without a size of its own, a path counts in the units of the file.
        let (pw, ph) = (size("w", w * 12700.0), size("h", h * 12700.0));
        let mut names = Names::new(w * 12700.0, h * 12700.0);
        for list in ["avLst", "gdLst"] {
            for g in child(n, list).iter().flat_map(|l| elements(*l)) {
                if let (Some(k), Some(f)) = (attr(g, "name"), attr(g, "fmla")) {
                    names.set(k, f);
                }
            }
        }
        let (kx, ky) = (w / pw, h / ph);
        for c in elements(p) {
            let pts: Vec<(f32, f32)> = elements(c).map(|p| (names.get(attr(p, "x").unwrap_or("0")) * kx, names.get(attr(p, "y").unwrap_or("0")) * ky)).collect();
            match (c.tag_name().name(), pts.as_slice()) {
                ("moveTo", [a]) => out.go(a.0, a.1),
                ("lnTo", [a]) => out.to(a.0, a.1),
                ("cubicBezTo", [a, b, c]) => out.curve(*a, *b, *c),
                ("quadBezTo", [a, b]) => {
                    let s = out.at;
                    let mix = |p: (f32, f32)| (p.0 + (a.0 - p.0) * 2.0 / 3.0, p.1 + (a.1 - p.1) * 2.0 / 3.0);
                    out.curve(mix(s), mix(*b), *b);
                }
                ("arcTo", _) => {
                    let g = |k: &str| names.get(attr(c, k).unwrap_or("0"));
                    let (rx, ry, mut from, turn) = (g("wR"), g("hR"), g("stAng") / 60000.0, g("swAng") / 60000.0);
                    let mut to = from + turn;
                    if as_seen && turn.abs() < 720.0 {
                        (from, to) = (seen(rx, ry, from), seen(rx, ry, to));
                    }
                    out.arc(rx * kx, ry * ky, from, to - from);
                }
                ("close", _) => out.close(),
                _ => {}
            }
        }
        list.push((std::mem::take(&mut out.out), attr(p, "fill"), !matches!(attr(p, "stroke"), Some("0" | "false"))));
    }
    list
}

/// The path of an old drawing, in the units of its own grid.
pub fn old(path: &str, size: (f32, f32), origin: (f32, f32), w: f32, h: f32) -> Option<Outline> {
    let mut p = Path::default();
    let (kx, ky) = (w / size.0.max(1.0), h / size.1.max(1.0));
    let bytes = path.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if !bytes[i].is_ascii_alphabetic() {
            i += 1;
            continue;
        }
        let start = i;
        while i < bytes.len() && bytes[i].is_ascii_alphabetic() && (i == start || bytes[start] == b'n' || bytes[start] == b'a' || bytes[start] == b'w' || bytes[start] == b'q') && i - start < 2 {
            i += 1;
        }
        let command = &path[start..i];
        let from = i;
        while i < bytes.len() && !bytes[i].is_ascii_alphabetic() {
            i += 1;
        }
        // A missing number is a zero: ",10" is the point (0, 10).
        let mut v: Vec<f32> = Vec::new();
        for part in path[from..i].trim().split(',') {
            let mut rest = part.trim();
            if rest.is_empty() {
                v.push(0.0);
            }
            while !rest.is_empty() {
                let end = rest[1..].find(|c: char| c == '-' || c.is_whitespace()).map_or(rest.len(), |e| e + 1);
                v.push(rest[..end].trim().parse().ok()?);
                rest = rest[end..].trim();
            }
        }
        if path[from..i].trim().is_empty() {
            v.clear();
        }
        let at = |x: f32, y: f32| ((x - origin.0) * kx, (y - origin.1) * ky);
        let by = |p: (f32, f32), x: f32, y: f32| (p.0 + x * kx, p.1 + y * ky);
        match command {
            "m" => {
                let (x, y) = at(v.first().copied().unwrap_or(0.0), v.get(1).copied().unwrap_or(0.0));
                p.go(x, y);
            }
            "t" => {
                let (x, y) = by(p.at, v.first().copied().unwrap_or(0.0), v.get(1).copied().unwrap_or(0.0));
                p.go(x, y);
            }
            "l" | "r" => {
                for c in v.chunks(2) {
                    let (x, y) = (c[0], c.get(1).copied().unwrap_or(0.0));
                    let (x, y) = if command == "l" { at(x, y) } else { by(p.at, x, y) };
                    p.to(x, y);
                }
            }
            "c" | "v" => {
                for c in v.chunks_exact(6) {
                    let o = p.at;
                    let f = |x: f32, y: f32| if command == "c" { at(x, y) } else { by(o, x, y) };
                    p.curve(f(c[0], c[1]), f(c[2], c[3]), f(c[4], c[5]));
                }
            }
            "x" => p.close(),
            "e" | "nf" | "ns" => {}
            // Formulas and arcs: the name of the shape says better.
            _ => return None,
        }
    }
    (p.out.segs.len() > 1).then_some(p.out)
}

/// The usual shapes, by name. A name that is not known gives a rectangle.
pub fn preset(name: &str, n: Option<Node>, w: f32, h: f32) -> Outline {
    let mut adj = HashMap::new();
    for g in n.and_then(|n| child(n, "avLst")).iter().flat_map(|l| elements(*l)) {
        if let (Some(k), Some(v)) = (attr(g, "name"), attr(g, "fmla").and_then(|f| f.strip_prefix("val ")).and_then(|v| v.trim().parse::<f32>().ok())) {
            adj.insert(k.to_string(), v / 100_000.0);
        }
    }
    let a = |k: &str, d: f32| adj.get(k).copied().unwrap_or(d);
    let s = w.min(h);
    let mut p = Path::default();
    let (cx, cy) = (w / 2.0, h / 2.0);
    let regular = |n: usize, turn: f32| -> Vec<(f32, f32)> {
        (0..n)
            .map(|i| {
                let t = (turn + i as f32 * 360.0 / n as f32).to_radians();
                (cx + cx * t.cos(), cy + cy * t.sin())
            })
            .collect()
    };
    let star = |n: usize, inner: f32| -> Vec<(f32, f32)> {
        (0..2 * n)
            .map(|i| {
                let t = (-90.0 + i as f32 * 180.0 / n as f32).to_radians();
                let k = if i % 2 == 0 { 1.0 } else { inner };
                (cx + cx * k * t.cos(), cy + cy * k * t.sin())
            })
            .collect()
    };
    match name {
        "line" | "straightConnector1" => {
            p.go(0.0, 0.0);
            p.to(w, h);
            p.out.open = true;
        }
        "bentConnector2" => {
            p.go(0.0, 0.0);
            p.to(w, 0.0);
            p.to(w, h);
            p.out.open = true;
        }
        "bentConnector3" | "bentConnector4" | "bentConnector5" => {
            let x = w * a("adj1", 0.5);
            p.go(0.0, 0.0);
            p.to(x, 0.0);
            p.to(x, h);
            p.to(w, h);
            p.out.open = true;
        }
        "curvedConnector2" | "curvedConnector3" | "curvedConnector4" | "curvedConnector5" => {
            let x = w * a("adj1", 0.5);
            p.go(0.0, 0.0);
            p.curve((x, 0.0), (x, h), (w, h));
            p.out.open = true;
        }
        "arc" => {
            let (st, en) = (a("adj1", 162.0) * 100_000.0 / 60000.0, a("adj2", 0.0) * 100_000.0 / 60000.0);
            let sweep = (en - st).rem_euclid(360.0);
            let t = st.to_radians();
            p.go(cx + cx * t.cos(), cy + cy * t.sin());
            p.arc(cx, cy, st, sweep);
            p.out.open = true;
        }
        "ellipse" | "flowChartConnector" => {
            p.go(w, cy);
            p.arc(cx, cy, 0.0, 360.0);
            p.close();
        }
        "donut" => {
            let k = s * a("adj", 0.25);
            p.go(w, cy);
            p.arc(cx, cy, 0.0, 360.0);
            p.close();
            p.go(w - k, cy);
            p.arc(cx - k, cy - k, 0.0, -360.0);
            p.close();
        }
        "roundRect" | "flowChartAlternateProcess" | "flowChartTerminator" | "round2SameRect" | "round1Rect" | "plaque" => {
            let r = s * if name == "flowChartTerminator" { 0.5 } else { a("adj", a("adj1", 0.16667)).clamp(0.0, 0.5) };
            let low = if name == "round2SameRect" { 0.0 } else { r };
            let left = if name == "round1Rect" { 0.0 } else { r };
            let low = low.min(left);
            p.go(left, 0.0);
            p.to(w - r, 0.0);
            p.arc(r, r, -90.0, 90.0);
            p.to(w, h - low);
            p.arc(low, low, 0.0, 90.0);
            p.to(low, h);
            p.arc(low, low, 90.0, 90.0);
            p.to(0.0, left);
            p.arc(left, left, 180.0, 90.0);
            p.close();
        }
        "snip1Rect" | "flowChartPunchedCard" | "snip2SameRect" | "foldedCorner" => {
            let k = s * a("adj", a("adj1", 0.16667));
            let l = if name == "snip1Rect" { 0.0 } else { k };
            if name == "foldedCorner" {
                return p.polygon(&[(0.0, 0.0), (w, 0.0), (w, h - k), (w - k, h), (0.0, h)]);
            }
            return p.polygon(&[(l, 0.0), (w - k, 0.0), (w, k), (w, h), (0.0, h), (0.0, l)]);
        }
        "triangle" | "flowChartExtract" => return p.polygon(&[(w * a("adj", 0.5), 0.0), (w, h), (0.0, h)]),
        "flowChartMerge" => return p.polygon(&[(0.0, 0.0), (w, 0.0), (cx, h)]),
        "rtTriangle" => return p.polygon(&[(0.0, 0.0), (w, h), (0.0, h)]),
        "diamond" | "flowChartDecision" => return p.polygon(&[(cx, 0.0), (w, cy), (cx, h), (0.0, cy)]),
        "parallelogram" | "flowChartInputOutput" => {
            let k = if name == "parallelogram" { s * a("adj", 0.25) } else { w / 5.0 };
            return p.polygon(&[(k, 0.0), (w, 0.0), (w - k, h), (0.0, h)]);
        }
        "trapezoid" | "flowChartManualOperation" => {
            let k = if name == "trapezoid" { s * a("adj", 0.25) } else { w / 5.0 };
            if name == "trapezoid" {
                return p.polygon(&[(k, 0.0), (w - k, 0.0), (w, h), (0.0, h)]);
            }
            return p.polygon(&[(0.0, 0.0), (w, 0.0), (w - k, h), (k, h)]);
        }
        "pentagon" => return p.polygon(&regular(5, -90.0)),
        "hexagon" | "flowChartPreparation" => {
            let k = if name == "hexagon" { s * a("adj", 0.25) } else { w / 5.0 };
            return p.polygon(&[(k, 0.0), (w - k, 0.0), (w, cy), (w - k, h), (k, h), (0.0, cy)]);
        }
        "octagon" => {
            let k = s * a("adj", 0.29289);
            return p.polygon(&[(k, 0.0), (w - k, 0.0), (w, k), (w, h - k), (w - k, h), (k, h), (0.0, h - k), (0.0, k)]);
        }
        "star4" => return p.polygon(&star(4, a("adj", 0.125) * 2.0)),
        "star5" => return p.polygon(&star(5, a("adj", 0.19098) * 2.0)),
        "star6" => return p.polygon(&star(6, a("adj", 0.28868) * 2.0)),
        "star8" => return p.polygon(&star(8, a("adj", 0.375) * 2.0)),
        "plus" | "mathPlus" => {
            let k = if name == "plus" { s * a("adj", 0.25) } else { s * 0.38 };
            return p.polygon(&[(k, 0.0), (w - k, 0.0), (w - k, k), (w, k), (w, h - k), (w - k, h - k), (w - k, h), (k, h), (k, h - k), (0.0, h - k), (0.0, k), (k, k)]);
        }
        "chevron" => {
            let k = s * a("adj", 0.5);
            return p.polygon(&[(0.0, 0.0), (w - k, 0.0), (w, cy), (w - k, h), (0.0, h), (k, cy)]);
        }
        "homePlate" | "flowChartOffpageConnector" => {
            if name != "homePlate" {
                return p.polygon(&[(0.0, 0.0), (w, 0.0), (w, h * 0.8), (cx, h), (0.0, h * 0.8)]);
            }
            let k = s * a("adj", 0.5);
            return p.polygon(&[(0.0, 0.0), (w - k, 0.0), (w, cy), (w - k, h), (0.0, h)]);
        }
        "rightArrow" | "leftArrow" | "notchedRightArrow" | "stripedRightArrow" => {
            let (t, k) = (h * (1.0 - a("adj1", 0.5)) / 2.0, (s * a("adj2", 0.5)).min(w));
            let notch = if name == "notchedRightArrow" { k * (1.0 - 2.0 * t / h) } else { 0.0 };
            let mut v = vec![(0.0, t), (w - k, t), (w - k, 0.0), (w, cy), (w - k, h), (w - k, h - t), (0.0, h - t), (notch, cy)];
            if name == "leftArrow" {
                v.iter_mut().for_each(|p| p.0 = w - p.0);
            }
            return p.polygon(&v);
        }
        "downArrow" | "upArrow" => {
            let (t, k) = (w * (1.0 - a("adj1", 0.5)) / 2.0, (s * a("adj2", 0.5)).min(h));
            let mut v = vec![(t, 0.0), (t, h - k), (0.0, h - k), (cx, h), (w, h - k), (w - t, h - k), (w - t, 0.0)];
            if name == "upArrow" {
                v.iter_mut().for_each(|p| p.1 = h - p.1);
            }
            return p.polygon(&v);
        }
        "leftRightArrow" => {
            let (t, k) = (h * (1.0 - a("adj1", 0.5)) / 2.0, (s * a("adj2", 0.5)).min(cx));
            return p.polygon(&[(0.0, cy), (k, 0.0), (k, t), (w - k, t), (w - k, 0.0), (w, cy), (w - k, h), (w - k, h - t), (k, h - t), (k, h)]);
        }
        "upDownArrow" => {
            let (t, k) = (w * (1.0 - a("adj1", 0.5)) / 2.0, (s * a("adj2", 0.5)).min(cy));
            return p.polygon(&[(cx, 0.0), (w, k), (w - t, k), (w - t, h - k), (w, h - k), (cx, h), (0.0, h - k), (t, h - k), (t, k), (0.0, k)]);
        }
        "wedgeRectCallout" | "wedgeRoundRectCallout" | "wedgeEllipseCallout" => {
            let (tx, ty) = (cx + w * a("adj1", -0.20833), cy + h * a("adj2", 0.625));
            let (dx, dy) = ((tx - cx) / w, (ty - cy) / h);
            let side = dx.abs() > dy.abs();
            let (ax, ay) = (if dx < 0.0 { w / 6.0 } else { w * 7.0 / 12.0 }, if dy < 0.0 { h / 6.0 } else { h * 7.0 / 12.0 });
            let mut v = vec![(0.0, 0.0)];
            if !side && dy < 0.0 {
                v.extend([(ax, 0.0), (tx, ty), (ax + w / 4.0, 0.0)]);
            }
            v.push((w, 0.0));
            if side && dx >= 0.0 {
                v.extend([(w, ay), (tx, ty), (w, ay + h / 4.0)]);
            }
            v.push((w, h));
            if !side && dy >= 0.0 {
                v.extend([(ax + w / 4.0, h), (tx, ty), (ax, h)]);
            }
            v.push((0.0, h));
            if side && dx < 0.0 {
                v.extend([(0.0, ay + h / 4.0), (tx, ty), (0.0, ay)]);
            }
            return p.polygon(&v);
        }
        "leftBrace" | "rightBrace" | "leftBracket" | "rightBracket" => {
            let r = (s * a("adj1", 0.08333)).min(h / 4.0);
            let brace = name.ends_with("Brace");
            let half = if brace { cx } else { w };
            p.go(w, 0.0);
            p.arc(half, r, -90.0, -90.0);
            if brace {
                let m = h * a("adj2", 0.5);
                p.to(half, m - r);
                p.arc(half, r, 0.0, 90.0);
                p.arc(half, r, -90.0, 90.0);
            }
            p.to(w - half, h - r);
            p.arc(half, r, 180.0, -90.0);
            if name.starts_with("right") {
                p.out.mirror(w);
            }
            p.out.open = true;
        }
        "flowChartDocument" => {
            p.go(0.0, 0.0);
            p.to(w, 0.0);
            p.to(w, h * 0.8);
            p.curve((cx, h * 0.8), (cx, h * 1.1), (0.0, h * 0.93));
            p.close();
        }
        "can" | "flowChartMagneticDisk" => {
            let k = s * a("adj", 0.25) / 2.0;
            p.go(0.0, k);
            p.arc(cx, k, 180.0, 180.0);
            p.to(w, h - k);
            p.arc(cx, k, 0.0, 180.0);
            p.close();
            p.go(w, k);
            p.arc(cx, k, 0.0, 180.0);
        }
        "cloud" | "cloudCallout" => {
            let n = 9;
            let at = |i: usize| {
                let t = (i as f32 * 360.0 / n as f32).to_radians();
                (cx + cx * 0.82 * t.cos(), cy + cy * 0.8 * t.sin())
            };
            let first = at(0);
            p.go(first.0, first.1);
            for i in 1..=n {
                let (a, b) = (p.at, at(i));
                let m = ((a.0 + b.0) / 2.0 - cx, (a.1 + b.1) / 2.0 - cy);
                p.curve((a.0 + m.0 * 0.45, a.1 + m.1 * 0.45), (b.0 + m.0 * 0.45, b.1 + m.1 * 0.45), b);
            }
            p.close();
        }
        "frame" => {
            let k = s * a("adj1", 0.125);
            p.poly(&[(0.0, 0.0), (w, 0.0), (w, h), (0.0, h)]);
            p.poly(&[(k, k), (k, h - k), (w - k, h - k), (w - k, k)]);
        }
        _ => {
            p.out.rect = true;
            return p.polygon(&[(0.0, 0.0), (w, 0.0), (w, h), (0.0, h)]);
        }
    }
    p.out
}

impl Outline {
    pub fn mirror(&mut self, w: f32) {
        self.each(|x, y| (w - x, y));
    }

    pub fn flip(&mut self, h: f32) {
        self.each(|x, y| (x, h - y));
    }

    pub fn each(&mut self, f: impl Fn(f32, f32) -> (f32, f32)) {
        for s in &mut self.segs {
            match s {
                Seg::Move(x, y) | Seg::Line(x, y) => (*x, *y) = f(*x, *y),
                Seg::Curve(c) => {
                    for i in 0..3 {
                        (c[2 * i], c[2 * i + 1]) = f(c[2 * i], c[2 * i + 1]);
                    }
                }
                Seg::Close => {}
            }
        }
    }

    /// Where the line ends, and the point before it.
    pub fn end(&self, first: bool) -> Option<((f32, f32), (f32, f32))> {
        let mut p: Vec<(f32, f32)> = Vec::new();
        for s in &self.segs {
            match s {
                Seg::Move(x, y) | Seg::Line(x, y) => p.push((*x, *y)),
                Seg::Curve(c) => p.extend([(c[0], c[1]), (c[2], c[3]), (c[4], c[5])]),
                Seg::Close => return None,
            }
        }
        if first {
            p.reverse();
        }
        let end = *p.last()?;
        let from = *p.iter().rev().find(|q| (q.0 - end.0).abs() + (q.1 - end.1).abs() > 0.01)?;
        Some((end, from))
    }
}
