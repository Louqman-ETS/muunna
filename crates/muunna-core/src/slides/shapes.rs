//! The outlines of the shapes of a slide, piece by piece: some are filled in a lighter or a darker colour,
//! some are only a line.

use super::theme::number;
use crate::doc::xml::{attr, child, elements};
use crate::word::geometry::{self, Path};
use crate::word::model::{Outline, Paint, Seg};
use roxmltree::Node;
use std::collections::HashMap;
use std::rc::Rc;

/// A piece of a shape.
#[derive(Clone, Debug)]
pub struct Piece {
    pub outline: Rc<Outline>,
    /// How much lighter it is filled, or darker under zero. Nothing for a mere line.
    pub fill: Option<f32>,
    /// Whether the line of the shape goes around it.
    pub line: bool,
}

const PLAIN: Option<f32> = Some(0.0);
const LIGHTER: Option<f32> = Some(0.4);
const LIGHT: Option<f32> = Some(0.2);
const DARK: Option<f32> = Some(-0.2);
const DARKER: Option<f32> = Some(-0.4);

/// The pieces of the shape that properties describe, in a box of this size.
pub fn read(pr: Option<Node>, geo: Option<Node>, w: f32, h: f32) -> Vec<Piece> {
    if let Some(c) = pr.and_then(|p| child(p, "custGeom")) {
        let list: Vec<Piece> = geometry::paths(c, w, h, true)
            .into_iter()
            .filter(|(o, ..)| !o.segs.is_empty())
            .map(|(o, fill, line)| Piece {
                outline: Rc::new(o),
                fill: match fill {
                    Some("none") => None,
                    Some("lighten") => LIGHTER,
                    Some("lightenLess") => LIGHT,
                    Some("darken") => DARKER,
                    Some("darkenLess") => DARK,
                    _ => PLAIN,
                },
                line,
            })
            .collect();
        if !list.is_empty() {
            return list;
        }
    }
    let name = geo.and_then(|g| attr(g, "prst")).unwrap_or("rect");
    preset(name, geo, w, h).unwrap_or_else(|| {
        let o = geometry::preset(name, geo, w, h);
        vec![Piece { fill: if o.open { None } else { PLAIN }, line: true, outline: Rc::new(o) }]
    })
}

/// A lighter or a darker paint.
pub fn shaded(p: &Paint, by: f32) -> Paint {
    let one = |c: [u8; 3]| c.map(|v| if by < 0.0 { v as f32 * (1.0 + by) } else { v as f32 + (255.0 - v as f32) * by } as u8);
    let all = |s: &[(f32, [u8; 3], f32)]| s.iter().map(|(at, c, a)| (*at, one(*c), *a)).collect();
    match p {
        Paint::Flat(c, a) => Paint::Flat(one(*c), *a),
        Paint::Blend(angle, s) => Paint::Blend(*angle, all(s)),
        Paint::Round(c, s) => Paint::Round(*c, all(s)),
    }
}

/// Everything that is filled, in one outline.
pub fn whole(pieces: &[Piece]) -> Outline {
    match pieces {
        [p] => (*p.outline).clone(),
        _ => Outline { segs: pieces.iter().filter(|p| p.fill.is_some()).flat_map(|p| p.outline.segs.clone()).collect(), ..Default::default() },
    }
}

fn piece(o: Outline, fill: Option<f32>, line: bool) -> Piece {
    Piece { outline: Rc::new(o), fill, line }
}

/// One closed outline, with its line.
fn plain(o: Outline) -> Option<Vec<Piece>> {
    Some(vec![piece(o, PLAIN, true)])
}

fn poly(points: &[(f32, f32)]) -> Outline {
    Path::default().polygon(points)
}

/// Lines through some points, not closed.
fn open(points: &[(f32, f32)]) -> Outline {
    let mut p = Path::default();
    for (i, (x, y)) in points.iter().enumerate() {
        if i == 0 { p.go(*x, *y) } else { p.to(*x, *y) }
    }
    p.out
}

fn oval(cx: f32, cy: f32, rx: f32, ry: f32) -> Outline {
    let mut p = Path::default();
    p.go(cx + rx, cy);
    p.arc(rx, ry, 0.0, 360.0);
    p.close();
    p.out
}

fn joined(list: impl IntoIterator<Item = Outline>) -> Outline {
    Outline { segs: list.into_iter().flat_map(|o| o.segs).collect(), ..Default::default() }
}

fn mapped(list: Option<Vec<Piece>>, f: impl Fn(f32, f32) -> (f32, f32) + Copy) -> Option<Vec<Piece>> {
    let turn = |p: Piece| {
        let mut o = (*p.outline).clone();
        o.each(f);
        Piece { outline: Rc::new(o), ..p }
    };
    list.map(|l| l.into_iter().map(turn).collect())
}

/// The corners of a rectangle, from the top left one: their size, cut straight or not.
fn corners(w: f32, h: f32, list: [(f32, bool); 4]) -> Outline {
    let mut p = Path::default();
    let at = [(0.0, 0.0), (w, 0.0), (w, h), (0.0, h)];
    // Along each side, from its corner to the next.
    let way = [(1.0, 0.0), (0.0, 1.0), (-1.0, 0.0), (0.0, -1.0)];
    for i in 0..4 {
        let (r, cut) = list[i];
        let ((x, y), (dx, dy), (ex, ey)) = (at[i], way[i], way[(i + 3) % 4]);
        let from = (x - ex * r, y - ey * r);
        if i == 0 { p.go(from.0, from.1) } else { p.to(from.0, from.1) }
        if r > 0.0 {
            if cut { p.to(x + dx * r, y + dy * r) } else { p.arc(r, r, 180.0 + 90.0 * i as f32, 90.0) }
        }
    }
    p.close();
    p.out
}

/// The shapes that need more than one piece, or that Word does not draw. The numbers are those that the standard gives.
fn preset(name: &str, geo: Option<Node>, w: f32, h: f32) -> Option<Vec<Piece>> {
    let mut adj = HashMap::new();
    for g in geo.and_then(|n| child(n, "avLst")).iter().flat_map(|l| elements(*l)) {
        if let (Some(k), Some(v)) = (attr(g, "name"), number(attr(g, "fmla").and_then(|f| f.trim().strip_prefix("val ")))) {
            adj.insert(k, v);
        }
    }
    let raw = |k: &str, d: f32| adj.get(k).copied().unwrap_or(d).clamp(-1e8, 1e8);
    // A part of a side; an angle in degrees.
    let part = |k: &str, d: f32| raw(k, d) / 100_000.0;
    let angle = |k: &str, d: f32| (raw(k, d) / 60000.0).rem_euclid(360.0);
    let s = w.min(h);
    let (cx, cy) = (w / 2.0, h / 2.0);
    // A place on the ellipse of the box.
    let on = |t: f32| (cx + cx * t.to_radians().cos(), cy + cy * t.to_radians().sin());
    let grid = |x: f32, y: f32| (w * x / 21600.0, h * y / 21600.0);
    let drawn = |list: &[(f32, f32)]| poly(&list.iter().map(|p| grid(p.0, p.1)).collect::<Vec<_>>());
    let regular = |n: usize, start: f32, kx: f32, ky: f32, y: f32| -> Vec<(f32, f32)> {
        (0..n)
            .map(|i| {
                let t = (start + 360.0 * i as f32 / n as f32).to_radians();
                (cx + cx * kx * t.cos(), y + cy * ky * t.sin())
            })
            .collect()
    };
    let star = |n: usize, inner: f32, kx: f32, ky: f32| -> Vec<(f32, f32)> {
        (0..2 * n)
            .map(|i| {
                let t = (-90.0 + 180.0 * i as f32 / n as f32).to_radians();
                let k = if i % 2 == 0 { 1.0 } else { inner * 2.0 };
                (cx + cx * kx * k * t.cos(), cy * ky + cy * ky * k * t.sin())
            })
            .collect()
    };
    let again = |name: &str, w: f32, h: f32| preset(name, geo, w, h);
    let mut p = Path::default();
    match name {
        "arc" | "pie" | "chord" => {
            let (d1, d2) = match name {
                "pie" => (0.0, 16_200_000.0),
                "chord" => (2_700_000.0, 16_200_000.0),
                _ => (16_200_000.0, 0.0),
            };
            let (from, to) = (angle("adj1", d1), angle("adj2", d2));
            let (from, to) = (geometry::seen(w, h, from), geometry::seen(w, h, to));
            let turn = (to - from).rem_euclid(360.0);
            let a = on(from);
            p.go(a.0, a.1);
            p.arc(cx, cy, from, turn);
            if name == "arc" {
                let line = std::mem::take(&mut p.out);
                p.out = line.clone();
                p.to(cx, cy);
                p.close();
                return Some(vec![piece(p.out, PLAIN, false), piece(line, None, true)]);
            }
            if name == "pie" {
                p.to(cx, cy);
            }
            p.close();
            plain(p.out)
        }
        "blockArc" => {
            let (from, to) = (angle("adj1", 10_800_000.0), angle("adj2", 0.0));
            let (from, to) = (geometry::seen(w, h, from), geometry::seen(w, h, to));
            let turn = match (to - from).rem_euclid(360.0) {
                0.0 => 360.0,
                t => t,
            };
            let d = s * part("adj3", 25000.0).clamp(0.0, 0.5);
            let a = on(from);
            p.go(a.0, a.1);
            p.arc(cx, cy, from, turn);
            let (rx, ry, t) = (cx - d, cy - d, to.to_radians());
            p.to(cx + rx * t.cos(), cy + ry * t.sin());
            p.arc(rx, ry, to, -turn);
            p.close();
            plain(p.out)
        }
        "noSmoking" => {
            let d = s * part("adj", 18750.0).clamp(0.0, 0.5);
            let (rx, ry) = (cx - d, cy - d);
            let mut list = vec![oval(cx, cy, cx, cy)];
            if rx > 0.0 && ry > 0.0 {
                let slope = h.atan2(w);
                let far = rx * ry / ((rx * slope.sin()).powi(2) + (ry * slope.cos()).powi(2)).sqrt();
                let (slope, half) = (slope.to_degrees(), (d / 2.0).atan2(far).to_degrees());
                for side in [0.0, 180.0] {
                    let mut p = Path::default();
                    let from = geometry::seen(rx, ry, slope + side + 180.0 - half);
                    let turn = geometry::seen(rx, ry, slope + side + half) - from;
                    let t = from.to_radians();
                    p.go(cx + rx * t.cos(), cy + ry * t.sin());
                    p.arc(rx, ry, from, turn);
                    p.close();
                    list.push(p.out);
                }
            }
            plain(joined(list))
        }
        "heart" => {
            let (a, b) = (w * 49.0 / 48.0, w * 10.0 / 48.0);
            p.go(cx, h / 4.0);
            p.curve((cx + b, -h / 3.0), (cx + a, h / 4.0), (cx, h));
            p.curve((cx - a, h / 4.0), (cx - b, -h / 3.0), (cx, h / 4.0));
            p.close();
            plain(p.out)
        }
        "corner" => {
            let (x, y) = ((s * part("adj2", 50000.0)).clamp(0.0, w), h - (s * part("adj1", 50000.0)).clamp(0.0, h));
            plain(poly(&[(0.0, 0.0), (x, 0.0), (x, y), (w, y), (w, h), (0.0, h)]))
        }
        "halfFrame" => {
            let x = (s * part("adj2", 33333.0)).clamp(0.0, w);
            let y = (s * part("adj1", 33333.0)).clamp(0.0, h - h * x / w.max(0.01));
            plain(poly(&[(0.0, 0.0), (w, 0.0), (w - y * w / h.max(0.01), y), (x, y), (x, h - x * h / w.max(0.01)), (0.0, h)]))
        }
        "diagStripe" => {
            let a = part("adj", 50000.0).clamp(0.0, 1.0);
            plain(poly(&[(0.0, h * a), (w * a, 0.0), (w, 0.0), (0.0, h)]))
        }
        "teardrop" => {
            let a = part("adj", 100_000.0).clamp(0.0, 2.0);
            let (x, y) = (cx + cx * a, cy - cy * a);
            p.go(0.0, cy);
            p.arc(cx, cy, 180.0, 90.0);
            quad(&mut p, ((cx + x) / 2.0, 0.0), (x, y));
            quad(&mut p, (w, (cy + y) / 2.0), (w, cy));
            p.arc(cx, cy, 0.0, 90.0);
            p.arc(cx, cy, 90.0, 90.0);
            p.close();
            plain(p.out)
        }
        "moon" => {
            let thick = w * part("adj", 50000.0).clamp(0.0, 0.875);
            p.go(w, h);
            p.arc(w, cy, 90.0, 180.0);
            p.arc(w - thick, cy, 270.0, -180.0);
            p.close();
            plain(p.out)
        }
        "smileyFace" => {
            let dy = h * part("adj", 4653.0).clamp(-0.04653, 0.04653);
            let eye = |x: f32| oval(w * (x + 1125.0) / 21600.0, h * 7570.0 / 21600.0, w * 1125.0 / 21600.0, h * 1125.0 / 21600.0);
            let y = h * 16515.0 / 21600.0;
            p.go(w * 4969.0 / 21600.0, y - dy);
            quad(&mut p, (cx, y + 3.0 * dy), (w * 16640.0 / 21600.0, y - dy));
            Some(vec![piece(oval(cx, cy, cx, cy), PLAIN, true), piece(joined([eye(6215.0), eye(13135.0)]), DARK, true), piece(p.out, None, true)])
        }
        "pentagon" => plain(poly(&regular(5, -90.0, 1.05146, 1.10557, cy * 1.10557))),
        "heptagon" => plain(poly(&regular(7, -90.0, 1.02572, 1.0521, cy * 1.0521))),
        "decagon" => plain(poly(&regular(10, 180.0, 1.0, 1.05146, cy))),
        "dodecagon" => plain(poly(&regular(12, 15.0, 1.03528, 1.03528, cy))),
        "star5" => plain(poly(&star(5, part("adj", 19098.0).clamp(0.0, 0.5), raw("hf", 105_146.0) / 1e5, raw("vf", 110_557.0) / 1e5))),
        "star6" => plain(poly(&star(6, part("adj", 28868.0).clamp(0.0, 0.5), raw("hf", 115_470.0) / 1e5, 1.0))),
        "star7" => plain(poly(&star(7, part("adj", 34601.0).clamp(0.0, 0.5), raw("hf", 102_572.0) / 1e5, raw("vf", 105_210.0) / 1e5))),
        "star10" => plain(poly(&star(10, part("adj", 42533.0).clamp(0.0, 0.5), raw("hf", 105_146.0) / 1e5, 1.0))),
        "star12" => plain(poly(&star(12, part("adj", 37500.0).clamp(0.0, 0.5), 1.0, 1.0))),
        "star16" => plain(poly(&star(16, part("adj", 37500.0).clamp(0.0, 0.5), 1.0, 1.0))),
        "star24" => plain(poly(&star(24, part("adj", 37500.0).clamp(0.0, 0.5), 1.0, 1.0))),
        "star32" => plain(poly(&star(32, part("adj", 37500.0).clamp(0.0, 0.5), 1.0, 1.0))),
        "lightningBolt" => plain(drawn(&[
            (8472.0, 0.0), (12860.0, 6080.0), (11050.0, 6797.0), (16577.0, 12007.0), (14767.0, 12877.0), (21600.0, 21600.0),
            (10012.0, 14915.0), (12222.0, 13987.0), (5022.0, 9705.0), (7602.0, 8382.0), (0.0, 3890.0),
        ])),
        "irregularSeal1" => plain(drawn(&[
            (10800.0, 5800.0), (14522.0, 0.0), (14155.0, 5325.0), (18380.0, 4457.0), (16702.0, 7315.0), (21097.0, 8137.0), (17607.0, 10475.0), (21600.0, 13290.0),
            (16837.0, 12942.0), (18145.0, 18095.0), (14020.0, 14457.0), (13247.0, 19737.0), (10532.0, 14935.0), (8485.0, 21600.0), (7715.0, 15627.0), (4762.0, 17617.0),
            (5667.0, 13937.0), (135.0, 14587.0), (3722.0, 11775.0), (0.0, 8615.0), (4627.0, 7617.0), (370.0, 2295.0), (7312.0, 6320.0), (8352.0, 2295.0),
        ])),
        "irregularSeal2" => plain(drawn(&[
            (11462.0, 4342.0), (14790.0, 0.0), (14525.0, 5777.0), (18007.0, 3172.0), (16380.0, 6532.0), (21600.0, 6645.0), (16985.0, 9402.0), (18270.0, 11290.0),
            (16380.0, 12310.0), (18877.0, 15632.0), (14640.0, 14350.0), (14942.0, 17370.0), (12180.0, 15935.0), (11612.0, 18842.0), (9872.0, 17370.0), (8700.0, 19712.0),
            (7527.0, 18125.0), (4917.0, 21600.0), (4805.0, 18240.0), (1285.0, 17825.0), (3330.0, 15370.0), (0.0, 12877.0), (3935.0, 11592.0), (1172.0, 8270.0),
            (5372.0, 7817.0), (4502.0, 3625.0), (8550.0, 6382.0), (9722.0, 1887.0),
        ])),
        "sun" => {
            let a = part("adj", 25000.0).clamp(0.125, 0.46875);
            let g = 0.5 - a;
            let (near, far) = (g * 0.923_889, g * 0.382_69);
            let (g5, g6) = (0.5 - near, 0.5 - far);
            let g10 = g5 * 0.75;
            let g12 = g10 + 0.03662;
            let g13 = g6 * 0.75 + 0.03662;
            let g14 = g6 * 0.75 + 0.125;
            let mut rays = Vec::new();
            // One ray to the right and one towards the corner, four times.
            let (ox, oy) = (18436.0 / 21600.0, 3163.0 / 21600.0);
            for (fx, fy) in [(1.0, 1.0), (-1.0, 1.0), (1.0, -1.0), (-1.0, -1.0)] {
                let m = |x: f32, y: f32| (cx + fx * (x - 0.5) * w, cy + fy * (y - 0.5) * h);
                rays.push(poly(&[m(ox, oy), m(1.0 - g12, g13), m(1.0 - g13, g12)]));
                if fx == fy {
                    rays.push(poly(&[m(1.0, 0.5), m(1.0 - g10, 1.0 - g14), m(1.0 - g10, g14)]));
                    rays.push(poly(&[m(0.5, 0.0), m(1.0 - g14, g10), m(g14, g10)]));
                }
            }
            rays.push(oval(cx, cy, w * g, h * g));
            plain(joined(rays))
        }
        "bevel" => {
            let k = s * part("adj", 12500.0).clamp(0.0, 0.5);
            let (r, b) = (w - k, h - k);
            let inner = [(k, k), (r, k), (r, b), (k, b)];
            let outer = [(0.0, 0.0), (w, 0.0), (w, h), (0.0, h)];
            let side = |i: usize, fill| piece(poly(&[outer[i], outer[(i + 1) % 4], inner[(i + 1) % 4], inner[i]]), fill, false);
            let lines = joined([poly(&outer), poly(&inner)].into_iter().chain((0..4).map(|i| open(&[outer[i], inner[i]]))));
            Some(vec![piece(poly(&inner), PLAIN, false), side(0, LIGHT), side(2, DARK), side(3, LIGHTER), side(1, DARKER), piece(lines, None, true)])
        }
        "cube" => {
            let k = s * part("adj", 25000.0).clamp(0.0, 1.0);
            let (x, y) = (w - k, h - k);
            let lines = joined([poly(&[(0.0, k), (k, 0.0), (w, 0.0), (w, y), (x, h), (0.0, h)]), open(&[(0.0, k), (x, k), (w, 0.0)]), open(&[(x, k), (x, h)])]);
            Some(vec![
                piece(poly(&[(0.0, k), (x, k), (x, h), (0.0, h)]), PLAIN, false),
                piece(poly(&[(x, k), (w, 0.0), (w, y), (x, h)]), DARK, false),
                piece(poly(&[(0.0, k), (k, 0.0), (w, 0.0), (x, k)]), LIGHT, false),
                piece(lines, None, true),
            ])
        }
        "can" | "flowChartMagneticDisk" => {
            let k = if name == "can" { (s * part("adj", 25000.0).max(0.0) / 2.0).min(cy / 2.0) } else { h / 6.0 };
            let mut body = Path::default();
            body.go(0.0, k);
            body.arc(cx, k, 180.0, 180.0);
            body.to(w, h - k);
            body.arc(cx, k, 0.0, 180.0);
            body.close();
            p.go(w, k);
            p.arc(cx, k, 0.0, 180.0);
            let lid = if name == "can" { LIGHTER } else { PLAIN };
            Some(vec![piece(body.out.clone(), PLAIN, false), piece(oval(cx, k, cx, k), lid, false), piece(joined([body.out, p.out]), None, true)])
        }
        "flowChartMagneticDrum" => {
            let k = w / 6.0;
            p.go(k, 0.0);
            p.to(w - k, 0.0);
            p.arc(k, cy, -90.0, 180.0);
            p.to(k, h);
            p.arc(k, cy, 90.0, 180.0);
            p.close();
            let mut end = Path::default();
            end.go(w - k, h);
            end.arc(k, cy, 90.0, 180.0);
            Some(vec![piece(p.out, PLAIN, true), piece(end.out, None, true)])
        }
        "flowChartDelay" => {
            p.go(0.0, 0.0);
            p.to(cx, 0.0);
            p.arc(cx, cy, -90.0, 180.0);
            p.to(0.0, h);
            p.close();
            plain(p.out)
        }
        "flowChartManualInput" => plain(poly(&[(0.0, h / 5.0), (w, 0.0), (w, h), (0.0, h)])),
        "flowChartPunchedCard" => plain(poly(&[(0.0, h / 5.0), (w / 5.0, 0.0), (w, 0.0), (w, h), (0.0, h)])),
        "flowChartPunchedTape" => {
            let (rx, ry) = (w / 4.0, h / 10.0);
            p.go(0.0, ry);
            p.arc(rx, ry, 180.0, -180.0);
            p.arc(rx, ry, 180.0, 180.0);
            p.to(w, h - ry);
            p.arc(rx, ry, 0.0, -180.0);
            p.arc(rx, ry, 0.0, 180.0);
            p.close();
            plain(p.out)
        }
        "flowChartMagneticTape" => {
            let slope = h.atan2(w).to_degrees();
            p.go(cx, h);
            p.arc(cx, cy, 90.0, 270.0 + slope);
            let y = p.at.1;
            p.to(w, y);
            p.to(w, h);
            p.close();
            plain(p.out)
        }
        "flowChartPredefinedProcess" => {
            let k = w / 8.0;
            Some(vec![piece(corners(w, h, [(0.0, true); 4]), PLAIN, true), piece(joined([open(&[(k, 0.0), (k, h)]), open(&[(w - k, 0.0), (w - k, h)])]), None, true)])
        }
        "flowChartInternalStorage" => {
            let (x, y) = (w / 8.0, h / 8.0);
            Some(vec![piece(corners(w, h, [(0.0, true); 4]), PLAIN, true), piece(joined([open(&[(x, 0.0), (x, h)]), open(&[(0.0, y), (w, y)])]), None, true)])
        }
        "flowChartSummingJunction" | "flowChartOr" => {
            let t = if name == "flowChartOr" { 0.0 } else { 45.0 };
            let across = joined([open(&[on(t), on(t + 180.0)]), open(&[on(t + 90.0), on(t + 270.0)])]);
            Some(vec![piece(oval(cx, cy, cx, cy), PLAIN, true), piece(across, None, true)])
        }
        "flowChartCollate" => plain(poly(&[(0.0, 0.0), (w, 0.0), (cx, cy), (w, h), (0.0, h), (cx, cy)])),
        "flowChartSort" => Some(vec![piece(poly(&[(cx, 0.0), (w, cy), (cx, h), (0.0, cy)]), PLAIN, true), piece(open(&[(0.0, cy), (w, cy)]), None, true)]),
        "flowChartOfflineStorage" => Some(vec![piece(poly(&[(0.0, 0.0), (w, 0.0), (cx, h)]), PLAIN, true), piece(open(&[(w * 0.4, h * 0.8), (w * 0.6, h * 0.8)]), None, true)]),
        "flowChartOnlineStorage" => {
            let k = w / 6.0;
            p.go(k, 0.0);
            p.to(w, 0.0);
            p.arc(k, cy, -90.0, -180.0);
            p.to(k, h);
            p.arc(k, cy, 90.0, 180.0);
            p.close();
            plain(p.out)
        }
        "flowChartDisplay" => {
            let k = w / 6.0;
            p.go(0.0, cy);
            p.to(k, 0.0);
            p.to(w - k, 0.0);
            p.arc(k, cy, -90.0, 180.0);
            p.to(k, h);
            p.close();
            plain(p.out)
        }
        "flowChartTerminator" => {
            let k = w * 3475.0 / 21600.0;
            p.go(k, 0.0);
            p.to(w - k, 0.0);
            p.arc(k, cy, -90.0, 180.0);
            p.to(k, h);
            p.arc(k, cy, 90.0, 180.0);
            p.close();
            plain(p.out)
        }
        "flowChartDocument" => {
            let c = [grid(21600.0, 17322.0), grid(10800.0, 17322.0), grid(10800.0, 23922.0), grid(0.0, 20172.0)];
            p.go(0.0, 0.0);
            p.to(w, 0.0);
            p.to(c[0].0, c[0].1);
            p.curve(c[1], c[2], c[3]);
            p.close();
            plain(p.out)
        }
        "flowChartMultidocument" => {
            let g = grid;
            let mut sheets = Vec::new();
            for (x, y) in [(2972.0, 0.0), (1532.0, 1815.0)] {
                sheets.push(piece(poly(&[g(x, y), g(x + 18628.0, y), g(x + 18628.0, y + 14392.0), g(x, y + 14392.0)]), PLAIN, true));
            }
            let c = [g(0.0, 3675.0), g(18595.0, 3675.0), g(18595.0, 18022.0), g(9298.0, 18022.0), g(9298.0, 23542.0), g(0.0, 20782.0)];
            p.go(c[0].0, c[0].1);
            p.to(c[1].0, c[1].1);
            p.to(c[2].0, c[2].1);
            p.curve(c[3], c[4], c[5]);
            p.close();
            sheets.push(piece(p.out, PLAIN, true));
            Some(sheets)
        }
        "roundRect" | "flowChartAlternateProcess" => plain(corners(w, h, [(s * part("adj", 16667.0).clamp(0.0, 0.5), false); 4])),
        "round1Rect" | "snip1Rect" => plain(corners(w, h, [(0.0, true), (s * part("adj", 16667.0).clamp(0.0, 0.5), name == "snip1Rect"), (0.0, true), (0.0, true)])),
        "round2SameRect" | "snip2SameRect" => {
            let c = |k, d| (s * part(k, d).clamp(0.0, 0.5), name == "snip2SameRect");
            let (a, b) = (c("adj1", 16667.0), c("adj2", 0.0));
            plain(corners(w, h, [a, a, b, b]))
        }
        "round2DiagRect" | "snip2DiagRect" => {
            let cut = name == "snip2DiagRect";
            let c = |k, d| (s * part(k, d).clamp(0.0, 0.5), cut);
            let (a, b) = if cut { (c("adj1", 0.0), c("adj2", 16667.0)) } else { (c("adj1", 16667.0), c("adj2", 0.0)) };
            plain(corners(w, h, [a, b, a, b]))
        }
        "snipRoundRect" => plain(corners(w, h, [(s * part("adj1", 16667.0).clamp(0.0, 0.5), false), (s * part("adj2", 16667.0).clamp(0.0, 0.5), true), (0.0, true), (0.0, true)])),
        "plaque" => {
            let r = s * part("adj", 16667.0).clamp(0.0, 0.5);
            p.go(0.0, r);
            p.arc(r, r, 90.0, -90.0);
            p.to(w - r, 0.0);
            p.arc(r, r, 180.0, -90.0);
            p.to(w, h - r);
            p.arc(r, r, 270.0, -90.0);
            p.to(r, h);
            p.arc(r, r, 0.0, -90.0);
            p.close();
            plain(p.out)
        }
        "foldedCorner" => {
            let k = s * part("adj", 16667.0).clamp(0.0, 0.5);
            let (x, y, d) = (w - k, h - k, k / 5.0);
            let lines = joined([open(&[(x, h), (x + d, y + d), (w, y), (x, h), (0.0, h), (0.0, 0.0), (w, 0.0), (w, y)])]);
            Some(vec![piece(poly(&[(0.0, 0.0), (w, 0.0), (w, y), (x, h), (0.0, h)]), PLAIN, false), piece(poly(&[(x, h), (x + d, y + d), (w, y)]), DARK, false), piece(lines, None, true)])
        }
        "bracketPair" => {
            let r = s * part("adj", 16667.0).clamp(0.0, 0.5);
            p.go(r, h);
            p.arc(r, r, 90.0, 90.0);
            p.to(0.0, r);
            p.arc(r, r, 180.0, 90.0);
            let mut right = Path::default();
            right.go(w - r, 0.0);
            right.arc(r, r, 270.0, 90.0);
            right.to(w, h - r);
            right.arc(r, r, 0.0, 90.0);
            Some(vec![piece(corners(w, h, [(r, false); 4]), PLAIN, false), piece(joined([p.out, right.out]), None, true)])
        }
        "bracePair" => {
            let r = s * part("adj", 8333.0).clamp(0.0, 0.25);
            let half = |p: &mut Path| {
                p.arc(r, r, 90.0, 90.0);
                p.to(r, cy + r);
                p.arc(r, r, 0.0, -90.0);
                p.arc(r, r, 90.0, -90.0);
                p.to(r, r);
                p.arc(r, r, 180.0, 90.0);
            };
            p.go(2.0 * r, h);
            half(&mut p);
            let left = p.out.clone();
            let mut right = left.clone();
            right.each(|x, y| (w - x, h - y));
            let mut inside = left.clone();
            inside.segs.extend(right.segs.iter().skip(1).cloned());
            // The other brace starts at the top.
            let (x, y) = (w - 2.0 * r, 0.0);
            inside.segs.insert(left.segs.len(), Seg::Line(x, y));
            inside.segs.push(Seg::Close);
            Some(vec![piece(inside, PLAIN, false), piece(joined([left, right]), None, true)])
        }
        "leftBracket" | "leftBrace" => {
            p.go(w, h);
            if name == "leftBracket" {
                let r = (s * part("adj", 8333.0)).clamp(0.0, cy);
                p.arc(w, r, 90.0, 90.0);
                p.to(0.0, r);
                p.arc(w, r, 180.0, 90.0);
            } else {
                let m = h * part("adj2", 50000.0).clamp(0.0, 1.0);
                let r = (s * part("adj1", 8333.0)).clamp(0.0, m.min(h - m) / 2.0);
                p.arc(cx, r, 90.0, 90.0);
                p.to(cx, m + r);
                p.arc(cx, r, 0.0, -90.0);
                p.arc(cx, r, 90.0, -90.0);
                p.to(cx, r);
                p.arc(cx, r, 180.0, 90.0);
            }
            let mut inside = p.out.clone();
            inside.segs.push(Seg::Close);
            Some(vec![piece(inside, PLAIN, false), piece(p.out, None, true)])
        }
        "rightBracket" => mapped(again("leftBracket", w, h), |x, y| (w - x, y)),
        "rightBrace" => mapped(again("leftBrace", w, h), |x, y| (w - x, y)),
        "bentArrow" => {
            let half = part("adj2", 25000.0).clamp(0.0, 0.5);
            let th = s * part("adj1", 25000.0).clamp(0.0, 2.0 * half);
            let wide = s * half;
            let over = wide - th / 2.0;
            let x = w - s * part("adj3", 25000.0).clamp(0.0, 0.5);
            let r = (s * part("adj4", 43750.0)).clamp(0.0, x.min(h - over).max(0.0));
            let r2 = (r - th).max(0.0);
            p.go(0.0, h);
            p.to(0.0, over + r);
            p.arc(r, r, 180.0, 90.0);
            for q in [(x, over), (x, 0.0), (w, wide), (x, 2.0 * wide), (x, over + th), (th + r2, over + th)] {
                p.to(q.0, q.1);
            }
            p.arc(r2, r2, 270.0, -90.0);
            p.to(th, h);
            p.close();
            plain(p.out)
        }
        "uturnArrow" => {
            let half = part("adj2", 25000.0).clamp(0.0, 0.25);
            let th = s * part("adj1", 25000.0).clamp(0.0, 2.0 * half);
            let wide = s * half;
            let over = wide - th / 2.0;
            let tip = h * part("adj5", 75000.0).clamp(0.0, 1.0);
            let y = (tip - s * part("adj3", 25000.0).max(0.0)).max(0.0);
            let x = w - over;
            let r = (s * part("adj4", 43750.0)).clamp(0.0, (x / 2.0).min(y).max(0.0));
            let r2 = (r - th).max(0.0);
            p.go(0.0, h);
            p.to(0.0, r);
            p.arc(r, r, 180.0, 90.0);
            p.to(x - r, 0.0);
            p.arc(r, r, 270.0, 90.0);
            for q in [(x, y), (w, y), (w - wide, tip), (w - 2.0 * wide, y), (x - th, y), (x - th, th + r2)] {
                p.to(q.0, q.1);
            }
            p.arc(r2, r2, 0.0, -90.0);
            p.to(th + r2, th);
            p.arc(r2, r2, 270.0, -90.0);
            p.to(th, h);
            p.close();
            plain(p.out)
        }
        "bentUpArrow" => {
            let (th, wide, y) = (s * part("adj1", 25000.0).clamp(0.0, 0.5), s * part("adj2", 25000.0).clamp(0.0, 0.5), s * part("adj3", 25000.0).clamp(0.0, 0.5));
            let x = w - wide;
            plain(poly(&[(0.0, h - th), (x - th / 2.0, h - th), (x - th / 2.0, y), (x - wide, y), (x, 0.0), (w, y), (x + th / 2.0, y), (x + th / 2.0, h), (0.0, h)]))
        }
        "leftUpArrow" | "leftRightUpArrow" | "quadArrow" => {
            let d = if name == "quadArrow" { 22500.0 } else { 25000.0 };
            let wide = s * part("adj2", d).clamp(0.0, 0.5);
            let t = (s * part("adj1", d) / 2.0).clamp(0.0, wide);
            let k = (s * part("adj3", d)).clamp(0.0, s / 2.0);
            let (x, y) = match name {
                "leftUpArrow" => (w - wide, h - wide),
                "quadArrow" => (cx, cy),
                _ => (cx, h - wide),
            };
            let mut v = vec![(0.0, y), (k, y - wide), (k, y - t), (x - t, y - t), (x - t, k), (x - wide, k), (x, 0.0), (x + wide, k), (x + t, k)];
            if name == "leftUpArrow" {
                v.push((x + t, y + t));
            } else {
                v.extend([(x + t, y - t), (w - k, y - t), (w - k, y - wide), (w, y), (w - k, y + wide), (w - k, y + t)]);
            }
            if name == "quadArrow" {
                v.extend([(x + t, y + t), (x + t, h - k), (x + wide, h - k), (x, h), (x - wide, h - k), (x - t, h - k), (x - t, y + t)]);
            }
            v.extend([(k, y + t), (k, y + wide)]);
            plain(poly(&v))
        }
        "stripedRightArrow" => {
            let t = h * (1.0 - part("adj1", 50000.0).clamp(0.0, 1.0)) / 2.0;
            let x = w - (s * part("adj2", 50000.0)).clamp(0.0, (w - s * 5.0 / 32.0).max(0.0));
            let bar = |a: f32, b: f32| poly(&[(a, t), (b, t), (b, h - t), (a, h - t)]);
            let k = s * 5.0 / 32.0;
            plain(joined([bar(0.0, s / 32.0), bar(s / 16.0, s / 8.0), poly(&[(k, t), (x, t), (x, 0.0), (w, cy), (x, h), (x, h - t), (k, h - t)])]))
        }
        "curvedRightArrow" => {
            let half = part("adj2", 50000.0).clamp(0.0, 1.0);
            let (th, wide) = (s * part("adj1", 25000.0).clamp(0.0, half), s * half);
            let ry = (cy - (th + wide) / 4.0).max(0.01);
            let long = (s * part("adj3", 25000.0)).clamp(0.0, w);
            let t = (-long / w.max(0.01)).acos().to_degrees();
            let y = ry + ry * t.to_radians().sin();
            let tip = h - wide / 2.0;
            // The part in front, with the arrow, then the one behind.
            p.go(0.0, ry);
            p.arc(w, ry, 180.0, t - 180.0);
            for q in [(w - long, tip - wide / 2.0), (w, tip), (w - long, h), (w - long, y + th)] {
                p.to(q.0, q.1);
            }
            p.arc(w, ry, t, 180.0 - t);
            p.close();
            let mut b = Path::default();
            b.go(0.0, ry + th);
            b.to(0.0, ry);
            b.arc(w, ry, 180.0, 90.0);
            b.to(w, th);
            b.arc(w, ry, 270.0, -90.0);
            b.close();
            Some(vec![piece(p.out, PLAIN, true), piece(b.out, DARK, true)])
        }
        "curvedLeftArrow" => mapped(again("curvedRightArrow", w, h), |x, y| (w - x, y)),
        "curvedDownArrow" => mapped(again("curvedRightArrow", h, w), |x, y| (y, x)),
        "curvedUpArrow" => mapped(again("curvedRightArrow", h, w), |x, y| (y, h - x)),
        "rightArrowCallout" | "leftRightArrowCallout" => {
            let two = name == "leftRightArrowCallout";
            let wide = (s * part("adj2", 25000.0)).clamp(0.0, cy);
            let t = (s * part("adj1", 25000.0) / 2.0).clamp(0.0, wide);
            let k = (s * part("adj3", 25000.0)).clamp(0.0, if two { cx } else { w });
            let size = w * part("adj4", if two { 48123.0 } else { 64977.0 }).clamp(0.0, 1.0);
            let x = if two { cx + size / 2.0 } else { size }.min(w - k);
            let mut v = vec![(x, 0.0), (x, cy - t), (w - k, cy - t), (w - k, cy - wide), (w, cy), (w - k, cy + wide), (w - k, cy + t), (x, cy + t), (x, h)];
            if two {
                let other: Vec<_> = v.iter().map(|q| (w - q.0, h - q.1)).collect();
                v.extend(other);
            } else {
                v.extend([(0.0, h), (0.0, 0.0)]);
            }
            plain(poly(&v))
        }
        "leftArrowCallout" => mapped(again("rightArrowCallout", w, h), |x, y| (w - x, y)),
        "downArrowCallout" => mapped(again("rightArrowCallout", h, w), |x, y| (y, x)),
        "upArrowCallout" => mapped(again("rightArrowCallout", h, w), |x, y| (y, h - x)),
        "upDownArrowCallout" => mapped(again("leftRightArrowCallout", h, w), |x, y| (y, x)),
        "wave" | "doubleWave" => {
            let n = if name == "wave" { 1 } else { 2 };
            let y = h * part("adj1", 12500.0 / n as f32).clamp(0.0, 0.2 / n as f32);
            let shift = w * part("adj2", 0.0).clamp(-0.1, 0.1) * 2.0;
            let (deep, wide) = (y * 10.0 / 3.0, w - shift.abs());
            let step = wide / n as f32;
            let (top, low) = ((-shift).max(0.0), shift.max(0.0));
            p.go(top, y);
            for i in 0..n {
                let x = top + step * i as f32;
                p.curve((x + step / 3.0, y - deep), (x + step * 2.0 / 3.0, y + deep), (x + step, y));
            }
            p.to(low + wide, h - y);
            for i in (0..n).rev() {
                let x = low + step * i as f32;
                p.curve((x + step * 2.0 / 3.0, h - y + deep), (x + step / 3.0, h - y - deep), (x, h - y));
            }
            p.close();
            plain(p.out)
        }
        "verticalScroll" => {
            let k = s * part("adj", 12500.0).clamp(0.0, 0.25);
            let (r, q) = (k / 2.0, k / 4.0);
            let (x, y) = (w - k, h - k);
            p.go(r, h);
            p.arc(r, r, 90.0, -90.0);
            p.to(r, h - r);
            p.arc(q, q, 90.0, -180.0);
            p.to(k, y);
            p.to(k, r);
            p.arc(r, r, 180.0, 90.0);
            p.to(w - r, 0.0);
            p.arc(r, r, 270.0, 180.0);
            p.to(x, k);
            p.to(x, h - r);
            p.arc(r, r, 0.0, 90.0);
            p.close();
            let mut roll = Path::default();
            roll.go(2.0 * k, r);
            roll.arc(r, r, 0.0, 90.0);
            roll.arc(q, q, 90.0, 180.0);
            roll.close();
            roll.go(k, h - r);
            roll.arc(r, r, 0.0, 270.0);
            roll.arc(q, q, 270.0, 180.0);
            roll.close();
            let mut l = Path::default();
            l.go(k, y);
            l.to(k, r);
            l.arc(r, r, 180.0, 90.0);
            l.to(w - r, 0.0);
            l.arc(r, r, 270.0, 180.0);
            l.to(x, k);
            l.to(x, h - r);
            l.arc(r, r, 0.0, 90.0);
            l.to(r, h);
            l.arc(r, r, 90.0, 180.0);
            l.close();
            l.go(k + r, 0.0);
            l.arc(r, r, 270.0, 180.0);
            l.arc(q, q, 90.0, 180.0);
            l.to(2.0 * k, r);
            l.go(x, k);
            l.to(k + r, k);
            l.go(r, y);
            l.arc(q, q, 270.0, 180.0);
            l.to(k, h - r);
            l.go(r, h);
            l.arc(r, r, 90.0, -90.0);
            l.to(k, y);
            Some(vec![piece(p.out, PLAIN, false), piece(roll.out, DARK, false), piece(l.out, None, true)])
        }
        "horizontalScroll" => mapped(again("verticalScroll", h, w), |x, y| (y, x)),
        "mathPlus" => {
            let t = s * part("adj1", 23520.0).clamp(0.0, 0.7349) / 2.0;
            let (dx, dy) = (w * 0.36745, h * 0.36745);
            plain(poly(&[
                (cx - dx, cy - t), (cx - t, cy - t), (cx - t, cy - dy), (cx + t, cy - dy), (cx + t, cy - t), (cx + dx, cy - t),
                (cx + dx, cy + t), (cx + t, cy + t), (cx + t, cy + dy), (cx - t, cy + dy), (cx - t, cy + t), (cx - dx, cy + t),
            ]))
        }
        "mathMinus" | "mathEqual" | "mathNotEqual" | "mathDivide" => {
            let dx = w * 0.36745;
            let bar = |y: f32, t: f32| poly(&[(cx - dx, y - t), (cx + dx, y - t), (cx + dx, y + t), (cx - dx, y + t)]);
            let t = h * part("adj1", 23520.0).clamp(0.0, 1.0) / 2.0;
            if name == "mathMinus" {
                return plain(bar(cy, t));
            }
            if name == "mathDivide" {
                let r = h * part("adj3", 11760.0).clamp(0.0, 0.25);
                let far = t + h * part("adj2", 5880.0).max(0.0) + r;
                return plain(joined([bar(cy, t), oval(cx, cy - far, r, r), oval(cx, cy + far, r, r)]));
            }
            let far = t + h * part(if name == "mathEqual" { "adj2" } else { "adj3" }, 11760.0).max(0.0) / 2.0;
            if name == "mathEqual" {
                return plain(joined([bar(cy - far, t), bar(cy + far, t)]));
            }
            // A bar across the two others.
            let a = (raw("adj2", 6_600_000.0) / 60000.0).clamp(70.0, 110.0).to_radians();
            let half = t / a.sin();
            let edge = |side: f32, y: f32| (cx + (y - cy) * a.cos() / a.sin() + side * half, y);
            let (l, r) = (|y: f32| edge(-1.0, y), |y: f32| edge(1.0, y));
            // Its end is square: one corner touches the top.
            let (ex, ey) = (2.0 * t * a.sin(), 2.0 * t * a.cos());
            let (a, b) = if a.cos() <= 0.0 { (l(0.0), (l(0.0).0 + ex, -ey)) } else { ((r(0.0).0 - ex, ey), r(0.0)) };
            let y = [cy - far - t, cy - far + t, cy + far - t, cy + far + t];
            let mut v = vec![a, b];
            for i in [0, 2] {
                v.extend([r(y[i]), (cx + dx, y[i]), (cx + dx, y[i + 1]), r(y[i + 1])]);
            }
            // The other half is the same, upside down.
            let other: Vec<_> = v.iter().map(|q| (w - q.0, h - q.1)).collect();
            v.extend(other);
            plain(poly(&v))
        }
        "mathMultiply" => {
            let long = (w * w + h * h).sqrt();
            let t = s * part("adj1", 23520.0).clamp(0.0, 0.51965) / 2.0;
            let (c, z) = (w / long.max(0.01), h / long.max(0.01));
            let far = (long * 0.51965 / 2.0).max(t);
            // The end of an arm, on both sides of its middle.
            let arm = |fx: f32, fy: f32, side: f32| (cx + fx * c * far - side * fy * z * t, cy + fy * z * far + side * fx * c * t);
            let (gx, gy) = (t / z.max(0.01), t / c.max(0.01));
            plain(poly(&[
                arm(-1.0, -1.0, -1.0), arm(-1.0, -1.0, 1.0), (cx, cy - gy), arm(1.0, -1.0, -1.0), arm(1.0, -1.0, 1.0), (cx + gx, cy),
                arm(1.0, 1.0, -1.0), arm(1.0, 1.0, 1.0), (cx, cy + gy), arm(-1.0, 1.0, -1.0), arm(-1.0, 1.0, 1.0), (cx - gx, cy),
            ]))
        }
        "wedgeRoundRectCallout" => {
            let (tx, ty) = (cx + w * part("adj1", -20833.0), cy + h * part("adj2", 62500.0));
            let r = s * part("adj3", 16667.0).clamp(0.0, 0.5);
            let (dx, dy) = ((tx - cx) / w.max(0.01), (ty - cy) / h.max(0.01));
            // The side that the point leaves from, and the half of it.
            let side = match dx.abs() > dy.abs() {
                true if dx > 0.0 => 1,
                true => 3,
                false if dy > 0.0 => 2,
                false => 0,
            };
            let (a, b) = if if side % 2 == 0 { dx } else { dy } > 0.0 { (7.0 / 12.0, 10.0 / 12.0) } else { (2.0 / 12.0, 5.0 / 12.0) };
            let at = |i: usize, t: f32| match i {
                0 => (w * t, 0.0),
                1 => (w, h * t),
                2 => (w * (1.0 - t), h),
                _ => (0.0, h * (1.0 - t)),
            };
            p.go(0.0, r);
            for i in 0..4 {
                p.arc(r, r, 180.0 + 90.0 * i as f32, 90.0);
                if i == side {
                    let (a, b) = if i < 2 { (a, b) } else { (1.0 - b, 1.0 - a) };
                    for q in [at(i, a), (tx, ty), at(i, b)] {
                        p.to(q.0, q.1);
                    }
                }
                let to = [(w - r, 0.0), (w, h - r), (r, h), (0.0, r)][i];
                p.to(to.0, to.1);
            }
            p.close();
            plain(p.out)
        }
        "wedgeEllipseCallout" => {
            let (dx, dy) = (w * part("adj1", -20833.0), h * part("adj2", 62500.0));
            let t = (dy * w).atan2(dx * h).to_degrees() + 11.0;
            let a = on(t);
            p.go(a.0, a.1);
            p.arc(cx, cy, t, 338.0);
            p.to(cx + dx, cy + dy);
            p.close();
            plain(p.out)
        }
        "cloud" | "cloudCallout" => {
            let g = |x: f32, y: f32| (w * x / 43200.0, h * y / 43200.0);
            let puff = |p: &mut Path, x: f32, y: f32, from: f32, turn: f32| {
                let r = g(x, y);
                let (a, b) = (geometry::seen(x, y, from / 60000.0), geometry::seen(x, y, (from + turn) / 60000.0));
                p.arc(r.0, r.1, a, b - a);
            };
            let a = g(3900.0, 14370.0);
            p.go(a.0, a.1);
            for (x, y, from, turn) in [
                (6753.0, 9190.0, -11_429_249.0, 7_426_832.0), (5333.0, 7267.0, -8_646_143.0, 5_396_714.0), (4365.0, 5945.0, -8_748_475.0, 5_983_381.0),
                (4857.0, 6595.0, -7_859_164.0, 7_034_504.0), (5333.0, 7273.0, -4_722_533.0, 6_541_615.0), (6775.0, 9220.0, -2_776_035.0, 7_816_140.0),
                (5785.0, 7867.0, 37_501.0, 6_842_000.0), (6752.0, 9215.0, 1_347_096.0, 6_910_353.0), (7720.0, 10543.0, 3_974_558.0, 4_542_661.0),
                (4360.0, 5918.0, -16_496_525.0, 8_804_134.0), (4345.0, 5945.0, -14_809_710.0, 9_151_131.0),
            ] {
                puff(&mut p, x, y, from, turn);
            }
            p.close();
            let mut list = vec![piece(p.out, PLAIN, true)];
            let mut l = Path::default();
            for (mx, my, x, y, from, turn) in [
                (4693.0, 26177.0, 4345.0, 5945.0, 5_204_520.0, 1_585_770.0), (6928.0, 34899.0, 4360.0, 5918.0, 4_416_628.0, 686_848.0), (16478.0, 39090.0, 6752.0, 9215.0, 8_257_449.0, 844_866.0),
                (28827.0, 34751.0, 6752.0, 9215.0, 387_196.0, 959_901.0), (34129.0, 22954.0, 5785.0, 7867.0, -4_217_541.0, 4_255_042.0), (41798.0, 15354.0, 5333.0, 7273.0, 1_819_082.0, 1_665_090.0),
                (38324.0, 5426.0, 4857.0, 6595.0, -824_660.0, 891_534.0), (29078.0, 3952.0, 4857.0, 6595.0, -8_950_887.0, 1_091_722.0), (22141.0, 4720.0, 4365.0, 5945.0, -9_809_656.0, 1_061_181.0),
                (14000.0, 5192.0, 6753.0, 9190.0, -4_002_417.0, 739_161.0), (4127.0, 15789.0, 6753.0, 9190.0, 9_459_261.0, 711_490.0),
            ] {
                let m = g(mx, my);
                l.go(m.0, m.1);
                puff(&mut l, x, y, from, turn);
            }
            list.push(piece(l.out, None, true));
            if name == "cloudCallout" {
                // Three bubbles from the cloud to the point.
                let (dx, dy) = (w * part("adj1", -20833.0), h * part("adj2", 62500.0));
                let t = (dy * w).atan2(dx * h);
                let edge = (cx * t.cos(), cy * t.sin());
                for (r, k) in [(1800.0, 0.2), (1200.0, 0.62), (600.0, 1.0)] {
                    let r = s * r / 21600.0;
                    list.push(piece(oval(cx + edge.0 + (dx - edge.0) * k, cy + edge.1 + (dy - edge.1) * k, r, r), PLAIN, true));
                }
            }
            Some(list)
        }
        "borderCallout1" | "borderCallout2" | "borderCallout3" | "callout1" | "callout2" | "callout3" | "accentCallout1" | "accentCallout2" | "accentCallout3" | "accentBorderCallout1" | "accentBorderCallout2" | "accentBorderCallout3" => {
            let list: &[f32] = match name.as_bytes()[name.len() - 1] {
                b'1' => &[18750.0, -8333.0, 112_500.0, -38333.0],
                b'2' => &[18750.0, -8333.0, 18750.0, -16667.0, 112_500.0, -46667.0],
                _ => &[18750.0, -8333.0, 18750.0, -16667.0, 100_000.0, -16667.0, 112_963.0, -8333.0],
            };
            let v: Vec<f32> = list.iter().enumerate().map(|(i, d)| part(&format!("adj{}", i + 1), *d)).collect();
            let points: Vec<_> = v.chunks_exact(2).map(|c| (w * c[1], h * c[0])).collect();
            let mut out = vec![piece(corners(w, h, [(0.0, true); 4]), PLAIN, name.to_ascii_lowercase().contains("border"))];
            if name.starts_with("accent") {
                out.push(piece(open(&[(points[0].0, 0.0), (points[0].0, h)]), None, true));
            }
            out.push(piece(open(&points), None, true));
            Some(out)
        }
        "bentConnector4" | "bentConnector5" => {
            let (x, y) = (w * part("adj1", 50000.0), h * part("adj2", 50000.0));
            let end = if name == "bentConnector4" { w } else { w * part("adj3", 50000.0) };
            let mut v = vec![(0.0, 0.0), (x, 0.0), (x, y), (end, y), (end, h)];
            if name == "bentConnector5" {
                v.push((w, h));
            }
            Some(vec![piece(open(&v), None, true)])
        }
        "curvedConnector2" => {
            p.go(0.0, 0.0);
            p.curve((cx, 0.0), (w, cy), (w, h));
            Some(vec![piece(p.out, None, true)])
        }
        "curvedConnector3" => {
            let x = w * part("adj1", 50000.0);
            p.go(0.0, 0.0);
            p.curve((x / 2.0, 0.0), (x, h / 4.0), (x, cy));
            p.curve((x, h * 0.75), ((w + x) / 2.0, h), (w, h));
            Some(vec![piece(p.out, None, true)])
        }
        "curvedConnector4" | "curvedConnector5" => {
            let (x, y) = (w * part("adj1", 50000.0), h * part("adj2", 50000.0));
            let end = if name == "curvedConnector4" { w } else { w * part("adj3", 50000.0) };
            let mid = (x + end) / 2.0;
            p.go(0.0, 0.0);
            p.curve((x / 2.0, 0.0), (x, y / 4.0), (x, y / 2.0));
            p.curve((x, y * 0.75), ((x + mid) / 2.0, y), (mid, y));
            if name == "curvedConnector4" {
                p.curve(((mid + w) / 2.0, y), (w, (h + y) / 2.0), (w, h));
            } else {
                p.curve(((mid + end) / 2.0, y), (end, (3.0 * y + h) / 4.0), (end, (y + h) / 2.0));
                p.curve((end, (y + 3.0 * h) / 4.0), ((end + w) / 2.0, h), (w, h));
            }
            Some(vec![piece(p.out, None, true)])
        }
        _ => None,
    }
}

/// A curve with one point of control.
fn quad(p: &mut Path, a: (f32, f32), b: (f32, f32)) {
    let s = p.at;
    let mix = |q: (f32, f32)| (q.0 + (a.0 - q.0) * 2.0 / 3.0, q.1 + (a.1 - q.1) * 2.0 / 3.0);
    p.curve(mix(s), mix(b), b);
}

#[cfg(test)]
mod tests {
    use super::*;

    const NAMES: &str = "arc pie chord blockArc noSmoking heart corner halfFrame diagStripe teardrop moon smileyFace pentagon heptagon decagon dodecagon \
        star5 star6 star7 star10 star12 star16 star24 star32 lightningBolt irregularSeal1 irregularSeal2 sun bevel cube can flowChartMagneticDisk \
        flowChartMagneticDrum flowChartDelay flowChartManualInput flowChartPunchedCard flowChartPunchedTape flowChartMagneticTape flowChartPredefinedProcess \
        flowChartInternalStorage flowChartSummingJunction flowChartOr flowChartCollate flowChartSort flowChartOfflineStorage flowChartOnlineStorage \
        flowChartDisplay flowChartTerminator flowChartDocument flowChartMultidocument roundRect round1Rect snip1Rect round2SameRect snip2SameRect \
        round2DiagRect snip2DiagRect snipRoundRect plaque foldedCorner bracketPair bracePair leftBracket rightBracket leftBrace rightBrace bentArrow uturnArrow \
        bentUpArrow leftUpArrow leftRightUpArrow quadArrow stripedRightArrow curvedRightArrow curvedLeftArrow curvedDownArrow curvedUpArrow rightArrowCallout \
        leftRightArrowCallout leftArrowCallout downArrowCallout upArrowCallout upDownArrowCallout wave doubleWave verticalScroll horizontalScroll mathPlus \
        mathMinus mathEqual mathNotEqual mathDivide mathMultiply wedgeRoundRectCallout wedgeEllipseCallout cloud cloudCallout borderCallout1 borderCallout2 \
        borderCallout3 callout1 accentCallout2 accentBorderCallout3 bentConnector4 bentConnector5 curvedConnector2 curvedConnector3 curvedConnector4 curvedConnector5";

    /// The points that the pen goes through, or those that bend its way too.
    fn numbers(o: &Outline, all: bool) -> Vec<f32> {
        let mut out = Vec::new();
        for s in &o.segs {
            match s {
                Seg::Move(x, y) | Seg::Line(x, y) => out.extend([*x, *y]),
                Seg::Curve(c) => out.extend(&c[if all { 0 } else { 4 }..]),
                Seg::Close => {}
            }
        }
        out
    }

    #[test]
    fn shapes_stay_in_their_box() {
        for name in NAMES.split_whitespace() {
            let form = preset(name, None, 80.0, 60.0).unwrap_or_else(|| panic!("{name} is not drawn"));
            assert!(form.iter().any(|p| p.line), "{name} has no line");
            if !name.contains("allout") {
                for p in &form {
                    assert!(numbers(&p.outline, false).iter().all(|v| (-16.0..96.0).contains(v)), "{name} stands out of its box: {:?}", p.outline);
                }
            }
        }
    }

    #[test]
    fn odd_sizes_and_values_give_numbers() {
        let odd = |v: &str| {
            let list: String = ["adj", "adj1", "adj2", "adj3", "adj4", "adj5"].iter().map(|k| format!(r#"<gd name="{k}" fmla="val {v}"/>"#)).collect();
            format!("<g><avLst>{list}</avLst></g>")
        };
        for v in ["0", "-1", "100000", "1e30", "-99999999999", "é"] {
            let xml = odd(v);
            let tree = roxmltree::Document::parse(&xml).unwrap();
            for name in NAMES.split_whitespace() {
                for (w, h) in [(80.0, 60.0), (0.0, 0.0), (0.0, 50.0), (70.0, 0.0), (0.001, 4000.0)] {
                    for p in preset(name, Some(tree.root_element()), w, h).unwrap() {
                        assert!(numbers(&p.outline, true).iter().all(|v| v.is_finite()), "{name} {w} x {h} with {v}");
                    }
                }
            }
        }
    }
}
