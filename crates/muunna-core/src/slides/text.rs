//! The text of a shape, with the styles it takes from the layout, the master and the presentation.

use super::theme::{Filling, Ink, Palette, emu, number, on, share};
use crate::doc::xml::{attr, child, elements};
use crate::word::model::{After, Align, Item, Kind, Label, Line, Paint, Para, ParaFmt, Rgb, Run, RunFmt, Tab, TabKind, Under};
use crate::word::number;
use crate::word::read::symbols;
use roxmltree::Node;
use std::collections::HashMap;
use std::rc::Rc;

/// Wide enough for any line: the text is not cut to the box.
const FREE: f32 = 20_000.0;

#[derive(Clone, Copy)]
enum Space {
    Lines(f32),
    Points(f32),
}

#[derive(Clone)]
enum Mark {
    None,
    Sign(String),
    Number(String, u32),
}

#[derive(Clone)]
struct Bullet {
    mark: Mark,
    font: Option<Rc<str>>,
    color: Option<Ink>,
    /// Part of the size of the text, or points.
    size: Space,
}

#[derive(Clone)]
struct Style {
    left: f32,
    first: f32,
    right: f32,
    align: Align,
    line: Space,
    before: Space,
    after: Space,
    rtl: bool,
    tabs: Vec<Tab>,
    bullet: Bullet,
    run: RunFmt,
}

/// What the text of a shape depends on.
pub struct Setting<'s, 'a> {
    pub palette: &'s Palette<'s>,
    /// Lists of levels, from the presentation to the shape.
    pub styles: Vec<Node<'a, 'a>>,
    /// The colour and the font given by the style of the shape, laid over the first of the lists.
    pub shape: Option<Node<'a, 'a>>,
    pub over: usize,
    /// Every run takes this colour.
    pub color: Option<Rgb>,
    /// Saved by PowerPoint so that the text fits: part of the size, and what the lines lose.
    pub shrink: (f32, f32),
    pub wrap: bool,
    pub slide: u32,
    pub links: &'s HashMap<String, String>,
}

fn space(n: Option<Node>) -> Option<Space> {
    elements(n?).find_map(|s| match s.tag_name().name() {
        "spcPct" => share(attr(s, "val")).map(|v| Space::Lines(v.clamp(0.0, 20.0))),
        "spcPts" => number(attr(s, "val")).map(|v| Space::Points((v / 100.0).clamp(0.0, 2000.0))),
        _ => None,
    })
}

impl Setting<'_, '_> {
    fn base(&self, level: usize) -> Style {
        let run = RunFmt { size: 18.0, color: self.palette.scheme("tx1"), ..Default::default() };
        let mut s = Style {
            left: 0.0,
            first: 0.0,
            right: 0.0,
            align: Align::Left,
            line: Space::Lines(1.0),
            before: Space::Lines(0.0),
            after: Space::Lines(0.0),
            rtl: false,
            tabs: Vec::new(),
            bullet: Bullet { mark: Mark::None, font: None, color: None, size: Space::Lines(1.0) },
            run,
        };
        if let Some(f) = self.palette.theme.and_then(|t| t.font("+mn-lt")) {
            s.run.font = f;
        }
        let name = format!("lvl{}pPr", level + 1);
        for (i, list) in self.styles.iter().enumerate() {
            if i == self.over {
                self.dress(&mut s);
            }
            for p in ["defPPr", &name].iter().filter_map(|n| child(*list, n)) {
                self.paragraph(p, &mut s);
                if let Some(r) = child(p, "defRPr") {
                    self.run(r, &mut s.run);
                }
            }
        }
        if self.over >= self.styles.len() {
            self.dress(&mut s);
        }
        s
    }

    fn dress(&self, s: &mut Style) {
        let Some(f) = self.shape else { return };
        if let Some((c, a)) = self.palette.inside(f) {
            (s.run.color, s.run.opacity) = (Some(c), a);
        }
        let name = if attr(f, "idx") == Some("major") { "+mj-lt" } else { "+mn-lt" };
        if let Some(f) = self.palette.theme.and_then(|t| t.font(name)) {
            s.run.font = f;
        }
    }

    /// Lays the properties of a paragraph over a style.
    fn paragraph(&self, n: Node, s: &mut Style) {
        let len = |k: &str| emu(attr(n, k));
        s.left = len("marL").unwrap_or(s.left);
        s.right = len("marR").unwrap_or(s.right);
        s.first = len("indent").unwrap_or(s.first);
        s.align = match attr(n, "algn") {
            Some("l") => Align::Left,
            Some("ctr") => Align::Center,
            Some("r") => Align::Right,
            Some("just" | "justLow") => Align::Justify,
            Some("dist" | "thaiDist") => Align::Distribute,
            _ => s.align,
        };
        if let Some(v) = attr(n, "rtl") {
            s.rtl = on(Some(v));
        }
        s.line = space(child(n, "lnSpc")).unwrap_or(s.line);
        s.before = space(child(n, "spcBef")).unwrap_or(s.before);
        s.after = space(child(n, "spcAft")).unwrap_or(s.after);
        if let Some(t) = child(n, "tabLst") {
            s.tabs = elements(t)
                .filter_map(|t| {
                    let kind = match attr(t, "algn") {
                        Some("ctr") => TabKind::Center,
                        Some("r") => TabKind::Right,
                        Some("dec") => TabKind::Decimal,
                        _ => TabKind::Left,
                    };
                    Some(Tab { at: emu(attr(t, "pos"))?, kind, leader: None })
                })
                .collect();
            s.tabs.sort_by(|a, b| a.at.total_cmp(&b.at));
        }
        for b in elements(n) {
            let v = &mut s.bullet;
            match b.tag_name().name() {
                "buNone" => v.mark = Mark::None,
                "buChar" => v.mark = attr(b, "char").filter(|c| !c.is_empty()).map_or(Mark::None, |c| Mark::Sign(c.to_string())),
                "buBlip" => v.mark = Mark::Sign("•".into()),
                "buAutoNum" => v.mark = Mark::Number(attr(b, "type").unwrap_or("arabicPeriod").to_string(), attr(b, "startAt").and_then(|v| v.parse().ok()).unwrap_or(1)),
                "buFont" => v.font = attr(b, "typeface").and_then(|f| self.palette.theme.map_or_else(|| Some(Rc::from(f)), |t| t.font(f))),
                "buFontTx" => v.font = None,
                "buClr" => v.color = self.palette.inside(b),
                "buClrTx" => v.color = None,
                "buSzPct" => v.size = Space::Lines(share(attr(b, "val")).unwrap_or(1.0).clamp(0.25, 4.0)),
                "buSzPts" => v.size = Space::Points((number(attr(b, "val")).unwrap_or(1800.0) / 100.0).clamp(1.0, 400.0)),
                "buSzTx" => v.size = Space::Lines(1.0),
                _ => {}
            }
        }
    }

    /// Lays the properties of a run over a format.
    fn run(&self, n: Node, f: &mut RunFmt) {
        if let Some(v) = number(attr(n, "sz")) {
            f.size = (v / 100.0).clamp(1.0, 4000.0);
        }
        let flag = |k: &str, old: bool| attr(n, k).map_or(old, |v| on(Some(v)));
        f.bold = flag("b", f.bold);
        f.italic = flag("i", f.italic);
        if let Some(u) = attr(n, "u") {
            let kind = match u {
                "none" => None,
                "words" => Some(Under::Words),
                "dbl" | "wavyDbl" => Some(Under::Double),
                "heavy" | "dottedHeavy" | "dashHeavy" => Some(Under::Thick),
                "dotted" => Some(Under::Dotted),
                "dash" | "dashLong" | "dotDash" | "dotDotDash" => Some(Under::Dashed),
                "wavy" | "wavyHeavy" => Some(Under::Wave),
                _ => Some(Under::Single),
            };
            f.under = kind.map(|k| (k, None));
        }
        if let Some(s) = attr(n, "strike") {
            f.strike = s == "sngStrike";
            f.double_strike = s == "dblStrike";
        }
        if let Some(c) = attr(n, "cap") {
            f.caps = c == "all";
            f.small_caps = c == "small";
        }
        if let Some(b) = share(attr(n, "baseline")) {
            f.sup = b > 0.0;
            f.sub = b < 0.0;
        }
        if let Some(s) = number(attr(n, "spc")) {
            f.spacing = (s / 100.0).clamp(-100.0, 400.0);
        }
        if let Some(k) = number(attr(n, "kern")) {
            f.kern = (k > 0.0).then_some(k / 100.0);
        }
        // Nothing, a colour, or no word of it.
        let ink = |n: Node| match self.palette.filling(n, None)? {
            Filling::Nothing => Some(None),
            Filling::Paint(Paint::Flat(c, a)) => Some(Some((c, a))),
            Filling::Paint(Paint::Blend(_, s) | Paint::Round(_, s)) => Some(Some((s[s.len() / 2].1, s.iter().map(|s| s.2).sum::<f32>() / s.len() as f32))),
            Filling::Picture(_) => None,
        };
        match ink(n) {
            Some(Some((c, a))) => (f.color, f.opacity) = (Some(c), a),
            Some(None) => f.opacity = 0.0,
            None => {}
        }
        if let Some(e) = child(n, "ln").and_then(ink) {
            f.edge = e;
        }
        if let Some((c, _)) = child(n, "highlight").and_then(|h| self.palette.inside(h)) {
            f.back = Some(c);
        }
        let font = |k: &str| child(n, k).and_then(|l| attr(l, "typeface")).and_then(|t| self.palette.theme.map_or_else(|| Some(Rc::from(t)), |th| th.font(t)));
        if let Some(v) = font("latin") {
            f.font = v;
        }
        if let Some(v) = font("ea") {
            f.ea_font = v;
        }
        if let Some(v) = font("cs") {
            f.cs_font = v;
        }
    }

    /// The format as it is drawn: the size after the shrinking, and the same look for every script.
    fn finish(&self, f: &RunFmt) -> RunFmt {
        let mut f = f.clone();
        if self.shrink.0 < 1.0 {
            // PowerPoint keeps whole sizes.
            f.size = (f.size * self.shrink.0).round().max(1.0);
        }
        f.cs_size = f.size;
        f.cs_bold = f.bold;
        f.cs_italic = f.italic;
        // Clear letters show by their outline: they take its colour.
        if let Some((c, a)) = f.edge.filter(|e| f.opacity < 0.1 && e.1 > f.opacity) {
            (f.color, f.opacity) = (Some(c), a);
        }
        if self.color.is_some() {
            f.color = self.color;
        }
        f
    }

    /// The paragraphs of a text body, or nothing when no text stands in it.
    pub fn read(&self, body: Node) -> Vec<Item> {
        let list: Vec<Node> = elements(body).filter(|n| n.tag_name().name() == "p").collect();
        let mut out = Vec::new();
        let mut filled = false;
        let mut counts: [Option<(String, u32)>; 9] = Default::default();
        for (i, p) in list.iter().enumerate() {
            let ppr = child(*p, "pPr");
            let level = ppr.and_then(|n| attr(n, "lvl")).and_then(|v| v.parse::<usize>().ok()).unwrap_or(0).min(8);
            let mut s = self.base(level);
            if let Some(n) = ppr {
                self.paragraph(n, &mut s);
                if let Some(r) = child(n, "defRPr") {
                    self.run(r, &mut s.run);
                }
            }
            let runs = self.runs(*p, &s.run);
            filled |= runs.iter().any(|r| matches!(&r.kind, Kind::Text(t) if !t.trim().is_empty()));
            let mut mark = s.run.clone();
            if let Some(e) = child(*p, "endParaRPr") {
                self.run(e, &mut mark);
            }
            let mark = Rc::new(self.finish(&mark));
            let size = runs.iter().map(|r| r.fmt.size).fold(0.0, f32::max);
            let size = if size > 0.0 { size } else { mark.size };
            let points = |v: Space| match v {
                Space::Lines(k) => k * 1.2 * size,
                Space::Points(p) => p,
            };
            // From right to left, the engine of Word counts the sides from the start of the line.
            let align = match s.align {
                Align::Left if s.rtl => Align::Right,
                Align::Right if s.rtl => Align::Left,
                a => a,
            };
            let mut fmt = ParaFmt {
                align,
                // The room over the first paragraph and under the last one does not show.
                before: if i == 0 { 0.0 } else { points(s.before) },
                after: if i + 1 == list.len() { 0.0 } else { points(s.after) },
                line: match s.line {
                    Space::Lines(k) => Line::Slide((k - self.shrink.1).max(0.1)),
                    Space::Points(p) => Line::Exactly(p.max(1.0)),
                },
                left: s.left,
                right: s.right,
                first: s.first,
                rtl: s.rtl,
                tabs: s.tabs.clone(),
                widow: false,
                ..Default::default()
            };
            if !self.wrap {
                // Lines grow on the side that the alignment leaves free.
                if fmt.align != Align::Right {
                    fmt.right -= FREE;
                }
                if matches!(fmt.align, Align::Right | Align::Center) {
                    fmt.left -= FREE;
                }
            }
            let label = runs.first().map(|r| r.fmt.clone()).and_then(|f| self.label(&s, &f, level, &mut counts));
            out.push(Item::Para(Para { fmt, runs, label, mark }));
        }
        if filled { out } else { Vec::new() }
    }

    fn label(&self, s: &Style, first: &Rc<RunFmt>, level: usize, counts: &mut [Option<(String, u32)>; 9]) -> Option<Label> {
        counts[level + 1..].iter_mut().for_each(|c| *c = None);
        let text = match &s.bullet.mark {
            Mark::Number(kind, start) => {
                let n = match &counts[level] {
                    Some((k, n)) if k == kind => n.saturating_add(1),
                    _ => *start,
                };
                counts[level] = Some((kind.clone(), n));
                numbered(kind, n)
            }
            m => {
                counts[level] = None;
                let Mark::Sign(c) = m else { return None };
                c.clone()
            }
        };
        let mut f = RunFmt { under: None, strike: false, double_strike: false, sup: false, sub: false, back: None, spacing: 0.0, ..(**first).clone() };
        f.size = match s.bullet.size {
            Space::Lines(k) => first.size * k,
            Space::Points(p) => p,
        };
        if let Some(b) = &s.bullet.font {
            f.font = b.clone();
        }
        if let Some((c, a)) = s.bullet.color.filter(|_| self.color.is_none()) {
            (f.color, f.opacity) = (Some(c), a);
        }
        let text = symbols(&text, &mut f);
        f.cs_size = f.size;
        Some(Label { text, fmt: Rc::new(f), after: if s.first < 0.0 { After::Tab } else { After::Nothing }, align: Align::Left })
    }

    fn runs(&self, p: Node, base: &RunFmt) -> Vec<Run> {
        let mut out = Vec::new();
        for r in elements(p) {
            let name = r.tag_name().name();
            if !matches!(name, "r" | "fld" | "br") {
                continue;
            }
            let mut f = base.clone();
            let pr = child(r, "rPr");
            if let Some(n) = pr {
                self.run(n, &mut f);
            }
            let click = pr.and_then(|n| child(n, "hlinkClick"));
            let link = click.and_then(|h| attr(h, "id")).and_then(|id| self.links.get(id)).map(|l| Rc::from(l.as_str()));
            if link.is_some() {
                // Unless told otherwise, a link has its own colour.
                if !click.is_some_and(|h| h.descendants().any(|n| n.tag_name().name() == "hlinkClr" && attr(n, "val") == Some("tx"))) {
                    if let Some(c) = self.palette.scheme("hlink") {
                        (f.color, f.opacity) = (Some(c), 1.0);
                    }
                }
                f.under = f.under.or(Some((Under::Single, None)));
            }
            let mut f = self.finish(&f);
            if name == "br" {
                out.push(Run { fmt: Rc::new(f), kind: Kind::Line, link: None });
                continue;
            }
            let own = child(r, "t").and_then(|t| t.text()).unwrap_or("");
            let text = if name == "fld" && attr(r, "type") == Some("slidenum") { self.slide.to_string() } else { own.replace("_x000B_", "\u{b}") };
            // Signs of a symbol font have codes of their own, and the font has its own name.
            if text.chars().any(|c| ('\u{f000}'..'\u{f100}').contains(&c))
                && let Some(s) = pr.and_then(|n| child(n, "sym")).and_then(|s| attr(s, "typeface"))
            {
                f.font = Rc::from(s);
            }
            let text = symbols(&text, &mut f);
            let small = Rc::new(RunFmt { size: f.size * 0.8, cs_size: f.size * 0.8, ..f.clone() });
            let f = Rc::new(f);
            let mut part = String::new();
            let mut low = false;
            let mut push = |part: &mut String, low: bool, kind: Option<Kind>| {
                let fmt = if low { &small } else { &f };
                if !part.is_empty() {
                    out.push(Run { fmt: fmt.clone(), kind: Kind::Text(std::mem::take(part)), link: link.clone() });
                }
                if let Some(kind) = kind {
                    out.push(Run { fmt: fmt.clone(), kind, link: None });
                }
            };
            for c in text.chars() {
                match c {
                    '\t' => push(&mut part, low, Some(Kind::Tab)),
                    '\u{b}' => push(&mut part, low, Some(Kind::Line)),
                    '\n' | '\r' => part.push(' '),
                    c if f.small_caps => {
                        // Small letters become capitals at four fifths of the size.
                        if c.is_lowercase() != low {
                            push(&mut part, low, None);
                            low = !low;
                        }
                        part.extend(c.to_uppercase());
                    }
                    c if f.caps => part.extend(c.to_uppercase()),
                    c => part.push(c),
                }
            }
            push(&mut part, low, None);
        }
        out
    }
}

/// A number in the way of the lists of PowerPoint.
fn numbered(kind: &str, n: u32) -> String {
    let (name, ending) = ["ParenBoth", "ParenR", "Period", "Plain", "Minus"].iter().find_map(|e| kind.strip_suffix(e).map(|k| (k, *e))).unwrap_or((kind, "Plain"));
    let text = match name {
        "alphaLc" => number::format(n, "lowerLetter"),
        "alphaUc" => number::format(n, "upperLetter"),
        "romanLc" => number::format(n, "lowerRoman"),
        "romanUc" => number::format(n, "upperRoman"),
        k if k.starts_with("circleNum") => char::from_u32(0x245Fu32.wrapping_add(n)).filter(|_| (1..=20).contains(&n)).map_or(n.to_string(), String::from),
        _ => n.to_string(),
    };
    match ending {
        "ParenBoth" => format!("({text})"),
        "ParenR" => format!("{text})"),
        "Period" => format!("{text}."),
        "Minus" => format!("- {text} -"),
        _ => text,
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn numbers_of_lists() {
        assert_eq!(super::numbered("arabicPeriod", 3), "3.");
        assert_eq!(super::numbered("alphaLcParenR", 2), "b)");
        assert_eq!(super::numbered("romanUcParenBoth", 4), "(IV)");
        assert_eq!(super::numbered("circleNumDbPlain", 1), "①");
    }
}
