//! From the XML of Word to the model, with styles, numbering and themes resolved.

use super::geometry;
use super::model::*;
use super::number;
use crate::doc::Picture;
use crate::doc::docx_read::named_highlight;
use crate::doc::xml::{self, Package, attr, child, elements};
use crate::doc::parse_color;
use crate::{Result, invalid};
use roxmltree::Node;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

type Rels = HashMap<String, (String, bool)>;

struct Style<'a> {
    node: Node<'a, 'a>,
    based: Option<&'a str>,
    kind: &'a str,
}

#[derive(Clone)]
struct Level<'a> {
    fmt: String,
    text: String,
    start: u32,
    /// A start stated by the list itself, not by its model.
    restart: bool,
    after: After,
    align: Align,
    legal: bool,
    node: Option<Node<'a, 'a>>,
}

struct List<'a> {
    model: String,
    levels: Vec<Level<'a>>,
}

#[derive(Clone, Default)]
struct Base {
    para: ParaFmt,
    run: RunFmt,
}

struct Field {
    code: String,
    result: bool,
    link: Option<Rc<str>>,
    /// The result is computed here, not taken from the file.
    live: bool,
}

struct Reader<'a> {
    pkg: Package,
    styles: HashMap<&'a str, Style<'a>>,
    default_para: Option<&'a str>,
    default_table: Option<&'a str>,
    lists: HashMap<&'a str, List<'a>>,
    counts: HashMap<String, [Option<u32>; 9]>,
    started: HashSet<(String, usize)>,
    fonts: (Option<Rc<str>>, Option<Rc<str>>),
    colors: HashMap<String, Rgb>,
    images: Vec<Picture>,
    loaded: HashMap<String, Option<usize>>,
    fields: Vec<Field>,
    note_numbers: (u32, u32),
    note_formats: (String, String),
    in_note: Option<String>,
    hints: bool,
    lost: crate::Lost,
    depth: usize,
}

fn tw(v: &str) -> Option<f32> {
    if let Some(p) = v.strip_suffix("pt") {
        return p.parse().ok();
    }
    v.parse::<f32>().ok().map(|v| v / 20.0)
}

fn twa(n: Node, name: &str) -> Option<f32> {
    attr(n, name).and_then(tw)
}

fn on(n: Node) -> bool {
    !matches!(attr(n, "val"), Some("0" | "false" | "off" | "none"))
}

fn emu(v: Option<&str>) -> f32 {
    v.and_then(|v| v.parse::<f32>().ok()).unwrap_or(0.0) / 12700.0
}

fn kid<'a, 'i>(n: Node<'a, 'i>, path: &[&str]) -> Option<Node<'a, 'i>> {
    path.iter().try_fold(n, |n, p| child(n, p))
}

fn val<'a>(n: Node<'a, '_>, name: &str) -> Option<&'a str> {
    child(n, name).and_then(|c| attr(c, "val"))
}

fn align(v: &str) -> Align {
    match v {
        "center" => Align::Center,
        "right" | "end" => Align::Right,
        "both" | "lowKashida" | "mediumKashida" | "highKashida" => Align::Justify,
        "distribute" | "thaiDistribute" => Align::Distribute,
        _ => Align::Left,
    }
}

fn color(v: Option<&str>) -> Option<Rgb> {
    v.filter(|v| *v != "auto").and_then(parse_color)
}

fn border(n: Node) -> Option<Border> {
    let v = attr(n, "val").unwrap_or("single");
    if matches!(v, "nil" | "none") {
        return None;
    }
    let kind = match v {
        "double" | "triple" | "thinThickSmallGap" | "thickThinSmallGap" => BorderKind::Double,
        "dotted" => BorderKind::Dotted,
        "dashed" | "dotDash" | "dotDotDash" | "dashSmallGap" => BorderKind::Dashed,
        _ => BorderKind::Single,
    };
    let size = attr(n, "sz").and_then(|v| v.parse::<f32>().ok()).unwrap_or(4.0) / 8.0;
    Some(Border {
        width: size.clamp(0.25, 12.0) * if v == "thick" { 1.5 } else { 1.0 },
        space: attr(n, "space").and_then(|v| v.parse().ok()).unwrap_or(0.0),
        color: color(attr(n, "color")).unwrap_or([0; 3]),
        kind,
    })
}

fn shade(n: Node) -> Option<Rgb> {
    let fill = color(attr(n, "fill"));
    // A pattern mixes two colours; a flat tint is close enough.
    let part = match attr(n, "val") {
        Some("solid") => 1.0,
        Some(p) => p.strip_prefix("pct").and_then(|p| p.parse::<f32>().ok()).unwrap_or(0.0) / 100.0,
        None => 0.0,
    };
    if part > 0.0 {
        let (a, b) = (fill.unwrap_or([255; 3]), color(attr(n, "color")).unwrap_or([0; 3]));
        let mix = |i: usize| (a[i] as f32 * (1.0 - part) + b[i] as f32 * part) as u8;
        return Some([mix(0), mix(1), mix(2)]);
    }
    fill
}

fn rels(pkg: &mut Package, part: &str) -> Rels {
    let path = match part.rsplit_once('/') {
        Some((d, f)) => format!("{d}/_rels/{f}.rels"),
        None => format!("_rels/{part}.rels"),
    };
    let mut out = HashMap::new();
    let Some(s) = pkg.text(&path) else { return out };
    let Ok(t) = xml::parse(&s) else { return out };
    for n in elements(t.root_element()) {
        if let (Some(id), Some(target)) = (attr(n, "Id"), attr(n, "Target")) {
            let external = attr(n, "TargetMode") == Some("External");
            let target = if external { target.to_string() } else { xml::resolve(part, target) };
            out.insert(id.to_string(), (target, external));
        }
    }
    out
}

pub fn read(data: Vec<u8>) -> Result<Doc> {
    let mut pkg = Package::open(data)?;
    let main = {
        let root = rels(&mut pkg, "");
        let mut found = "word/document.xml".to_string();
        for (t, external) in root.values() {
            if !external && t.ends_with(".xml") && t.contains("document") {
                found = t.clone();
            }
        }
        found
    };
    let body = pkg.text(&main).ok_or_else(|| invalid("not a Word document"))?;
    let dir = main.rsplit_once('/').map_or(String::new(), |d| format!("{}/", d.0));
    let mut text = |name: &str| pkg.text(&format!("{dir}{name}")).unwrap_or_else(|| "<x/>".into());
    let (styles, numbering, settings, theme) = (text("styles.xml"), text("numbering.xml"), text("settings.xml"), text("theme/theme1.xml"));
    let notes = [("footnote", text("footnotes.xml")), ("endnote", text("endnotes.xml"))];
    let (styles, numbering, settings, theme) = (xml::parse(&styles)?, xml::parse(&numbering)?, xml::parse(&settings)?, xml::parse(&theme)?);
    let mut doc = Doc { compat: 12, tab: 36.0, ..Default::default() };
    if let Some(s) = pkg.text("docProps/core.xml")
        && let Ok(t) = xml::parse(&s)
    {
        for n in elements(t.root_element()) {
            let v = n.text().map(|s| s.trim().to_string()).filter(|s| !s.is_empty());
            match n.tag_name().name() {
                "title" => doc.title = v,
                "creator" => doc.author = v,
                "language" => doc.lang = v,
                _ => {}
            }
        }
    }
    let set = settings.root_element();
    doc.even_odd = child(set, "evenAndOddHeaders").is_some_and(on);
    doc.tab = child(set, "defaultTabStop").and_then(|n| twa(n, "val")).filter(|t| *t > 1.0).unwrap_or(36.0);
    if let Some(c) = child(set, "compat") {
        doc.add_up = child(c, "doNotUseHTMLParagraphAutoSpacing").is_some_and(on);
        for s in elements(c).filter(|s| attr(*s, "name") == Some("compatibilityMode")) {
            doc.compat = attr(s, "val").and_then(|v| v.parse().ok()).unwrap_or(12);
        }
    }

    let mut r = Reader {
        pkg,
        styles: HashMap::new(),
        default_para: None,
        default_table: None,
        lists: HashMap::new(),
        counts: HashMap::new(),
        started: HashSet::new(),
        fonts: (None, None),
        colors: HashMap::new(),
        images: Vec::new(),
        loaded: HashMap::new(),
        fields: Vec::new(),
        note_numbers: (0, 0),
        note_formats: ("decimal".into(), "lowerRoman".into()),
        in_note: None,
        hints: false,
        lost: crate::Lost::default(),
        depth: 0,
    };
    r.theme(theme.root_element());
    let mut base = Base::default();
    r.read_styles(styles.root_element(), &mut base);
    r.read_numbering(numbering.root_element());
    if doc.lang.is_none() {
        doc.lang = styles.descendants().find(|n| n.tag_name().name() == "lang").and_then(|n| attr(n, "val")).map(str::to_string);
    }

    for (kind, s) in &notes {
        let Ok(t) = xml::parse(s) else { continue };
        let rel = rels(&mut r.pkg, &format!("{dir}{kind}s.xml"));
        for n in elements(t.root_element()) {
            if let (Some(id), None) = (attr(n, "id"), attr(n, "type")) {
                r.in_note = Some(format!("{kind}{id}"));
                let items = r.blocks(n, &rel, &base);
                doc.notes.insert(format!("{kind}{id}"), items);
            }
        }
        r.in_note = None;
    }

    let tree = xml::parse(&body)?;
    let b = child(tree.root_element(), "body").ok_or_else(|| invalid("empty Word document"))?;
    let rel = rels(&mut r.pkg, &main);
    let mut sections: Vec<Section> = Vec::new();
    let mut items = Vec::new();
    r.body(b, &rel, &base, &mut items, &mut sections);
    let last = child(b, "sectPr");
    if last.is_some() || !items.is_empty() || sections.is_empty() {
        let s = r.section(last, &rel, &base, sections.last(), items);
        sections.push(s);
    }
    doc.sections = sections;
    doc.images = r.images;
    doc.hints = r.hints;
    doc.lost = r.lost;
    Ok(doc)
}

impl<'a> Reader<'a> {
    fn theme(&mut self, t: Node) {
        let find = |name: &str| t.descendants().find(|n| n.tag_name().name() == name);
        let font = |kind: &str| {
            let f = child(find(kind)?, "latin").and_then(|l| attr(l, "typeface")).filter(|f| !f.is_empty())?;
            Some(Rc::from(f))
        };
        self.fonts = (font("majorFont"), font("minorFont"));
        for c in find("clrScheme").iter().flat_map(|c| elements(*c)) {
            let v = elements(c).next().and_then(|v| attr(v, "lastClr").or_else(|| attr(v, "val"))).and_then(parse_color);
            if let Some(v) = v {
                self.colors.insert(c.tag_name().name().to_string(), v);
            }
        }
        for (a, b) in [("tx1", "dk1"), ("bg1", "lt1"), ("tx2", "dk2"), ("bg2", "lt2")] {
            if let Some(c) = self.colors.get(b).copied() {
                self.colors.insert(a.into(), c);
            }
        }
    }

    fn read_styles(&mut self, root: Node<'a, 'a>, base: &mut Base) {
        for n in elements(root) {
            match n.tag_name().name() {
                "docDefaults" => {
                    if let Some(p) = kid(n, &["rPrDefault", "rPr"]) {
                        self.run(p, &mut base.run);
                    }
                    if let Some(p) = kid(n, &["pPrDefault", "pPr"]) {
                        self.para(p, &mut base.para);
                    }
                }
                "style" => {
                    let Some(id) = attr(n, "styleId") else { continue };
                    let kind = attr(n, "type").unwrap_or("paragraph");
                    if attr(n, "default").is_some_and(|d| d != "0" && d != "false") {
                        match kind {
                            "paragraph" => self.default_para = Some(id),
                            "table" => self.default_table = Some(id),
                            _ => {}
                        }
                    }
                    self.styles.insert(id, Style { node: n, based: val(n, "basedOn"), kind });
                }
                _ => {}
            }
        }
    }

    /// The style and its ancestors, oldest first.
    fn chain(&self, id: &str, kind: &str) -> Vec<Node<'a, 'a>> {
        let mut out = Vec::new();
        let mut cur = self.styles.get(id);
        while let Some(s) = cur.filter(|s| s.kind == kind) {
            out.push(s.node);
            if out.len() > 20 {
                break;
            }
            cur = s.based.and_then(|b| self.styles.get(b));
        }
        out.reverse();
        out
    }

    fn read_numbering(&mut self, root: Node<'a, 'a>) {
        let level = |l: Node<'a, 'a>| Level {
            fmt: val(l, "numFmt").unwrap_or("decimal").to_string(),
            text: val(l, "lvlText").unwrap_or("").to_string(),
            start: val(l, "start").and_then(|v| v.parse().ok()).unwrap_or(1),
            restart: false,
            after: match val(l, "suff") {
                Some("space") => After::Space,
                Some("nothing") => After::Nothing,
                _ => After::Tab,
            },
            align: val(l, "lvlJc").map_or(Align::Left, align),
            legal: child(l, "isLgl").is_some_and(on),
            node: Some(l),
        };
        let empty = Level { fmt: "none".into(), text: String::new(), start: 1, restart: false, after: After::Nothing, align: Align::Left, legal: false, node: None };
        let mut models: HashMap<&str, (Vec<Level<'a>>, Option<&str>)> = HashMap::new();
        let mut by_style: HashMap<&str, &str> = HashMap::new();
        let index = |n: Node| attr(n, "ilvl").and_then(|v| v.parse::<usize>().ok()).filter(|i| *i < 9);
        for a in elements(root).filter(|n| n.tag_name().name() == "abstractNum") {
            let mut levels = vec![empty.clone(); 9];
            for l in elements(a).filter(|n| n.tag_name().name() == "lvl") {
                if let Some(i) = index(l) {
                    levels[i] = level(l);
                }
            }
            let id = attr(a, "abstractNumId").unwrap_or("");
            if let Some(s) = val(a, "styleLink") {
                by_style.insert(s, id);
            }
            models.insert(id, (levels, val(a, "numStyleLink")));
        }
        for n in elements(root).filter(|n| n.tag_name().name() == "num") {
            let (Some(id), Some(mut model)) = (attr(n, "numId"), val(n, "abstractNumId")) else { continue };
            if let Some((_, Some(link))) = models.get(model)
                && let Some(m) = by_style.get(link)
            {
                model = m;
            }
            let Some((levels, _)) = models.get(model) else { continue };
            let mut levels = levels.clone();
            for o in elements(n).filter(|n| n.tag_name().name() == "lvlOverride") {
                let Some(i) = index(o) else { continue };
                if let Some(l) = child(o, "lvl") {
                    levels[i] = level(l);
                }
                if let Some(s) = val(o, "startOverride").and_then(|v| v.parse().ok()) {
                    levels[i].start = s;
                    levels[i].restart = true;
                }
            }
            self.lists.insert(id, List { model: model.to_string(), levels });
        }
    }

    fn font(&self, n: Node, names: &[&str], themes: &[&str]) -> Option<Rc<str>> {
        for t in themes {
            if let Some(t) = attr(n, t) {
                let f = if t.starts_with("major") { &self.fonts.0 } else { &self.fonts.1 };
                if f.is_some() {
                    return f.clone();
                }
            }
        }
        names.iter().find_map(|a| attr(n, a)).filter(|f| !f.is_empty()).map(Rc::from)
    }

    /// Lays run properties over `f`.
    fn run(&self, rpr: Node, f: &mut RunFmt) {
        for n in elements(rpr) {
            let half = || attr(n, "val").and_then(|v| v.trim_end_matches("pt").parse::<f32>().ok()).map(|v| v / 2.0);
            match n.tag_name().name() {
                "rFonts" => {
                    if let Some(v) = self.font(n, &["ascii", "hAnsi"], &["asciiTheme", "hAnsiTheme"]) {
                        f.font = v;
                    }
                    if let Some(v) = self.font(n, &["cs"], &[]) {
                        f.cs_font = v;
                    }
                    if let Some(v) = self.font(n, &["eastAsia"], &[]) {
                        f.ea_font = v;
                    }
                }
                "sz" => f.size = half().filter(|s| *s > 0.0).unwrap_or(f.size),
                "szCs" => f.cs_size = half().filter(|s| *s > 0.0).unwrap_or(f.cs_size),
                "b" => f.bold = on(n),
                "i" => f.italic = on(n),
                "bCs" => f.cs_bold = on(n),
                "iCs" => f.cs_italic = on(n),
                "u" => {
                    let kind = match attr(n, "val") {
                        Some("none") | None => None,
                        Some("words") => Some(Under::Words),
                        Some("double" | "wavyDouble") => Some(Under::Double),
                        Some("thick" | "dottedHeavy" | "dashedHeavy") => Some(Under::Thick),
                        Some("dotted") => Some(Under::Dotted),
                        Some("dash" | "dashLong" | "dotDash" | "dotDotDash") => Some(Under::Dashed),
                        Some("wave" | "wavyHeavy") => Some(Under::Wave),
                        _ => Some(Under::Single),
                    };
                    f.under = kind.map(|k| (k, color(attr(n, "color"))));
                }
                "strike" => f.strike = on(n),
                "dstrike" => f.double_strike = on(n),
                "color" => f.color = color(attr(n, "val")),
                "highlight" => f.back = attr(n, "val").and_then(named_highlight),
                "shd" => f.back = f.back.or(shade(n)),
                "vertAlign" => {
                    f.sup = attr(n, "val") == Some("superscript");
                    f.sub = attr(n, "val") == Some("subscript");
                }
                "position" => f.raise = half().unwrap_or(0.0),
                "spacing" => f.spacing = twa(n, "val").unwrap_or(0.0),
                "w" => f.scale = attr(n, "val").and_then(|v| v.trim_end_matches('%').parse::<f32>().ok()).map_or(1.0, |v| (v / 100.0).clamp(0.1, 6.0)),
                "caps" => f.caps = on(n),
                "smallCaps" => f.small_caps = on(n),
                "vanish" | "specVanish" => f.hidden = on(n),
                "kern" => f.kern = half().filter(|v| *v > 0.0),
                "rtl" => f.rtl = on(n),
                "bdr" => f.border = border(n),
                _ => {}
            }
        }
    }

    /// Lays paragraph properties over `f`.
    fn para(&self, ppr: Node, f: &mut ParaFmt) {
        for n in elements(ppr) {
            match n.tag_name().name() {
                "jc" => f.align = attr(n, "val").map_or(Align::Left, align),
                "spacing" => {
                    let auto = |v: &str| attr(n, v).is_some_and(|v| v == "1" || v == "true" || v == "on");
                    if let Some(v) = twa(n, "before") {
                        f.before = v;
                    }
                    if let Some(v) = twa(n, "after") {
                        f.after = v;
                    }
                    if attr(n, "beforeAutospacing").is_some() {
                        f.auto_before = auto("beforeAutospacing");
                    }
                    if attr(n, "afterAutospacing").is_some() {
                        f.auto_after = auto("afterAutospacing");
                    }
                    if let Some(v) = attr(n, "line").and_then(|v| v.trim_end_matches("pt").parse::<f32>().ok()) {
                        f.line = match attr(n, "lineRule") {
                            Some("exact") => Line::Exactly(v.abs() / 20.0),
                            Some("atLeast") => Line::AtLeast(v.abs() / 20.0),
                            _ => Line::Auto((v.abs() / 240.0).max(0.01)),
                        };
                    }
                }
                "ind" => {
                    if let Some(v) = twa(n, "left").or_else(|| twa(n, "start")) {
                        f.left = v;
                    }
                    if let Some(v) = twa(n, "right").or_else(|| twa(n, "end")) {
                        f.right = v;
                    }
                    if let Some(v) = twa(n, "firstLine") {
                        f.first = v;
                    }
                    if let Some(v) = twa(n, "hanging") {
                        f.first = -v;
                    }
                }
                "contextualSpacing" => f.contextual = on(n),
                "keepNext" => f.keep_next = on(n),
                "keepLines" => f.keep_lines = on(n),
                "pageBreakBefore" => f.page_before = on(n),
                "widowControl" => f.widow = on(n),
                "bidi" => f.rtl = on(n),
                "outlineLvl" => f.outline = attr(n, "val").and_then(|v| v.parse().ok()).filter(|v| *v < 9),
                "shd" => f.shade = shade(n),
                "tabs" => {
                    for t in elements(n) {
                        let Some(at) = twa(t, "pos") else { continue };
                        f.tabs.retain(|x| (x.at - at).abs() > 0.2);
                        let kind = match attr(t, "val") {
                            Some("clear") => continue,
                            Some("center") => TabKind::Center,
                            Some("right" | "end") => TabKind::Right,
                            Some("decimal") => TabKind::Decimal,
                            Some("bar") => TabKind::Bar,
                            _ => TabKind::Left,
                        };
                        let leader = match attr(t, "leader") {
                            Some("dot") => Some('.'),
                            Some("middleDot") => Some('·'),
                            Some("hyphen") => Some('-'),
                            Some("underscore" | "heavy") => Some('_'),
                            _ => None,
                        };
                        f.tabs.push(Tab { at, kind, leader });
                    }
                    f.tabs.sort_by(|a, b| a.at.total_cmp(&b.at));
                }
                "pBdr" => {
                    for b in elements(n) {
                        let i = match b.tag_name().name() {
                            "top" => 0,
                            "left" | "start" => 1,
                            "bottom" => 2,
                            "right" | "end" => 3,
                            "between" => 4,
                            _ => continue,
                        };
                        f.borders[i] = Some(border(b));
                    }
                }
                "numPr" => {
                    let level = val(n, "ilvl").and_then(|v| v.parse::<usize>().ok()).map(|l| l.min(8));
                    match val(n, "numId") {
                        Some("0") => f.num = None,
                        Some(id) => f.num = Some((Rc::from(id), level.unwrap_or(0))),
                        None => {
                            if let (Some((_, l)), Some(v)) = (&mut f.num, level) {
                                *l = v;
                            }
                        }
                    }
                }
                "framePr" => {
                    // Each part of the frame may come from another style.
                    let mut k = f.frame.take().unwrap_or(Frame {
                        drop_lines: None,
                        w: None,
                        h: None,
                        x: Place::At(From::Column, 0.0),
                        y: Place::At(From::Paragraph, 0.0),
                        gap: 0.0,
                        beside: true,
                    });
                    let from = |v: Option<&str>, old: From, d: From| match v {
                        Some("page") => From::Page,
                        Some("margin") => From::Margin,
                        Some(_) => d,
                        None => old,
                    };
                    let old = |p: Place| match p {
                        Place::At(f, _) | Place::Align(f, _) | Place::Middle(f, _) => f,
                    };
                    let (hx, vy) = (from(attr(n, "hAnchor"), old(k.x), From::Column), from(attr(n, "vAnchor"), old(k.y), From::Paragraph));
                    let to = |p: Place, f: From| match p {
                        Place::At(_, v) => Place::At(f, v),
                        Place::Align(_, a) => Place::Align(f, a),
                        Place::Middle(_, v) => Place::Middle(f, v),
                    };
                    (k.x, k.y) = (to(k.x, hx), to(k.y, vy));
                    if let Some(d) = attr(n, "dropCap") {
                        k.drop_lines = (d != "none").then(|| attr(n, "lines").and_then(|l| l.parse().ok()).unwrap_or(3));
                    }
                    k.w = twa(n, "w").filter(|w| *w > 0.0).or(k.w);
                    k.h = twa(n, "h").filter(|h| *h > 0.0).or(k.h);
                    if let Some(a) = attr(n, "xAlign") {
                        k.x = Place::Align(hx, align(a));
                    } else if let Some(x) = twa(n, "x") {
                        k.x = Place::At(hx, x);
                    }
                    match attr(n, "yAlign") {
                        Some("center") => k.y = Place::Align(vy, Align::Center),
                        Some("bottom") => k.y = Place::Align(vy, Align::Right),
                        Some("top") => k.y = Place::Align(vy, Align::Left),
                        _ => {
                            if let Some(y) = twa(n, "y") {
                                k.y = Place::At(vy, y);
                            }
                        }
                    }
                    k.gap = twa(n, "hSpace").unwrap_or(k.gap);
                    if let Some(w) = attr(n, "wrap") {
                        k.beside = !matches!(w, "notBeside" | "none" | "topAndBottom");
                    }
                    f.frame = (attr(n, "yAlign") != Some("inline")).then_some(k);
                }
                _ => {}
            }
        }
    }

    fn section(&mut self, sect: Option<Node>, rel: &Rels, base: &Base, prev: Option<&Section>, items: Vec<Item>) -> Section {
        let mut s = Section {
            w: 612.0,
            h: 792.0,
            top: 72.0,
            right: 72.0,
            bottom: 72.0,
            left: 72.0,
            header: 36.0,
            footer: 36.0,
            cols: Vec::new(),
            col_line: false,
            start: Start::NextPage,
            title_page: false,
            headers: prev.map_or([None, None, None], |p| p.headers.clone()),
            footers: prev.map_or([None, None, None], |p| p.footers.clone()),
            first_number: None,
            number_format: "decimal".into(),
            valign: VAlign::Top,
            items,
        };
        let mut cols = None;
        for n in sect.iter().flat_map(|s| elements(*s)) {
            match n.tag_name().name() {
                "pgSz" => {
                    s.w = twa(n, "w").filter(|v| *v > 36.0).unwrap_or(s.w);
                    s.h = twa(n, "h").filter(|v| *v > 36.0).unwrap_or(s.h);
                }
                "pgMar" => {
                    let g = |k: &str, d: f32| twa(n, k).unwrap_or(d);
                    s.top = g("top", s.top);
                    s.bottom = g("bottom", s.bottom);
                    s.left = g("left", s.left) + g("gutter", 0.0);
                    s.right = g("right", s.right);
                    s.header = g("header", s.header);
                    s.footer = g("footer", s.footer);
                }
                "type" => {
                    s.start = match attr(n, "val") {
                        Some("continuous") => Start::Continuous,
                        Some("evenPage") => Start::Even,
                        Some("oddPage") => Start::Odd,
                        _ => Start::NextPage,
                    }
                }
                "titlePg" => s.title_page = on(n),
                "vAlign" => s.valign = valign(attr(n, "val")),
                "pgNumType" => {
                    s.first_number = attr(n, "start").and_then(|v| v.parse().ok());
                    s.number_format = attr(n, "fmt").unwrap_or("decimal").into();
                }
                "cols" => cols = Some(n),
                "headerReference" | "footerReference" => {
                    let i = match attr(n, "type") {
                        Some("first") => 1,
                        Some("even") => 2,
                        _ => 0,
                    };
                    let Some((path, false)) = attr(n, "id").and_then(|id| rel.get(id)).cloned() else { continue };
                    let part = self.pkg.text(&path).and_then(|t| {
                        let tree = xml::parse(&t).ok()?;
                        let rel = rels(&mut self.pkg, &path);
                        Some(Rc::new(self.blocks(tree.root_element(), &rel, base)))
                    });
                    if n.tag_name().name() == "headerReference" { s.headers[i] = part } else { s.footers[i] = part }
                }
                _ => {}
            }
        }
        let width = (s.w - s.left - s.right).max(20.0);
        if let Some(c) = cols {
            let n = attr(c, "num").and_then(|v| v.parse::<usize>().ok()).unwrap_or(1).clamp(1, 12);
            let gap = twa(c, "space").unwrap_or(36.0);
            s.col_line = attr(c, "sep").is_some_and(|v| v == "1" || v == "true");
            let own: Vec<_> = elements(c).filter(|e| e.tag_name().name() == "col").map(|e| (twa(e, "w").unwrap_or(0.0), twa(e, "space").unwrap_or(0.0))).collect();
            if attr(c, "equalWidth").is_some_and(|v| v == "0" || v == "false") && !own.is_empty() && own.iter().all(|w| w.0 > 5.0) {
                s.cols = own;
            } else {
                s.cols = vec![(((width - gap * (n - 1) as f32) / n as f32).max(10.0), gap); n];
            }
        }
        if s.cols.is_empty() {
            s.cols = vec![(width, 0.0)];
        }
        s
    }

    fn body(&mut self, parent: Node, rel: &Rels, base: &Base, items: &mut Vec<Item>, sections: &mut Vec<Section>) {
        for n in elements(parent) {
            match n.tag_name().name() {
                "sdt" => {
                    if let Some(c) = child(n, "sdtContent") {
                        self.body(c, rel, base, items, sections);
                    }
                }
                "p" => {
                    let sect = kid(n, &["pPr", "sectPr"]);
                    let p = self.paragraph(n, rel, base);
                    // A paragraph that only carries the end of a section takes no room.
                    let empty = p.as_ref().is_some_and(|p| p.runs.is_empty() && p.label.is_none());
                    let bare = kid(n, &["pPr"]).is_some_and(|p| elements(p).all(|c| matches!(c.tag_name().name(), "sectPr" | "rPr" | "pStyle")));
                    if !(sect.is_some() && empty && bare && !items.is_empty()) {
                        items.extend(p.map(Item::Para));
                    }
                    if sect.is_some() {
                        let s = self.section(sect, rel, base, sections.last(), std::mem::take(items));
                        sections.push(s);
                    }
                }
                _ => self.block(n, rel, base, items),
            }
        }
    }

    fn blocks(&mut self, parent: Node, rel: &Rels, base: &Base) -> Vec<Item> {
        let mut out = Vec::new();
        if self.depth < 24 {
            self.depth += 1;
            for n in elements(parent) {
                self.block(n, rel, base, &mut out);
            }
            self.depth -= 1;
        }
        out
    }

    fn block(&mut self, n: Node, rel: &Rels, base: &Base, out: &mut Vec<Item>) {
        match n.tag_name().name() {
            "p" => out.extend(self.paragraph(n, rel, base).map(Item::Para)),
            "tbl" => out.extend(self.table(n, rel, base).map(Item::Table)),
            "sdt" => {
                for c in child(n, "sdtContent").iter().flat_map(|c| elements(*c)) {
                    self.block(c, rel, base, out);
                }
            }
            "ins" | "moveTo" | "customXml" | "smartTag" => {
                for c in elements(n) {
                    self.block(c, rel, base, out);
                }
            }
            "AlternateContent" => {
                for c in choice(n).iter().flat_map(|c| elements(*c)) {
                    self.block(c, rel, base, out);
                }
            }
            _ => {}
        }
    }

    fn paragraph(&mut self, p: Node, rel: &Rels, base: &Base) -> Option<Para> {
        let ppr = child(p, "pPr");
        let style = ppr.and_then(|n| val(n, "pStyle")).filter(|s| self.styles.contains_key(s)).or(self.default_para).unwrap_or("");
        let mut fmt = base.para.clone();
        let mut run = base.run.clone();
        let chain = self.chain(style, "paragraph");
        // The list of the style comes under what the style says itself.
        let own = |n: &Node<'a, 'a>| child(*n, "pPr");
        let mut from_style = ParaFmt::default();
        for n in chain.iter().filter_map(own) {
            self.para(n, &mut from_style);
        }
        if let Some((id, l)) = &from_style.num
            && let Some(n) = self.lists.get(&**id).and_then(|t| t.levels[*l].node).and_then(|n| child(n, "pPr"))
        {
            self.para(n, &mut fmt);
        }
        for n in &chain {
            if let Some(n) = child(*n, "pPr") {
                self.para(n, &mut fmt);
            }
            if let Some(n) = child(*n, "rPr") {
                self.run(n, &mut run);
            }
        }
        if let Some(n) = ppr {
            let mut direct = ParaFmt::default();
            if let Some(num) = child(n, "numPr") {
                direct.num = fmt.num.clone();
                let level = val(num, "ilvl").and_then(|v| v.parse::<usize>().ok()).unwrap_or(0).min(8);
                if let Some(id) = val(num, "numId")
                    && let Some(l) = self.lists.get(id).and_then(|t| t.levels[level].node).and_then(|n| child(n, "pPr"))
                {
                    self.para(l, &mut fmt);
                } else if val(num, "numId") == Some("0") {
                    // Taking a paragraph out of a list also drops the indent of the list.
                    fmt.left = 0.0;
                    fmt.first = 0.0;
                }
            }
            self.para(n, &mut fmt);
        }
        fmt.style = Rc::from(style);
        if fmt.auto_before {
            fmt.before = 14.0;
        }
        if fmt.auto_after {
            fmt.after = 14.0;
        }
        let mut mark = run.clone();
        if let Some(n) = ppr.and_then(|n| child(n, "rPr")) {
            self.run(n, &mut mark);
            // The mark was deleted or hidden: nothing to show if the paragraph is empty.
        }
        let run = Rc::new(run);
        let mut runs = Vec::new();
        self.inlines(p, rel, &run, &mut runs, None);
        let label = fmt.num.clone().and_then(|(id, l)| self.label(&id, l, &mark));
        let empty = runs.is_empty() && label.is_none();
        let gone = ppr.and_then(|n| child(n, "rPr")).is_some_and(|n| child(n, "del").is_some() || child(n, "moveFrom").is_some());
        if empty && (mark.hidden || gone) {
            return None;
        }
        Some(Para { fmt, runs, label, mark: Rc::new(mark) })
    }

    fn label(&mut self, id: &str, level: usize, mark: &RunFmt) -> Option<Label> {
        let list = self.lists.get(id)?;
        let l = &list.levels[level];
        let count = self.counts.entry(list.model.clone()).or_insert([None; 9]);
        if l.restart && self.started.insert((id.to_string(), level)) {
            count[level] = None;
        }
        count[level] = Some(count[level].map_or(l.start, |v| v + 1));
        for (i, deeper) in count.iter_mut().enumerate().skip(level + 1) {
            let keep = list.levels[i].node.and_then(|n| val(n, "lvlRestart")).is_some_and(|v| v == "0");
            if !keep {
                *deeper = None;
            }
        }
        let count = *count;
        let mut fmt = mark.clone();
        fmt.under = None;
        if let Some(r) = l.node.and_then(|n| child(n, "rPr")) {
            self.run(r, &mut fmt);
        }
        let mut text = String::new();
        if l.fmt == "bullet" {
            text = symbols(&l.text, &mut fmt);
        } else {
            let mut it = l.text.chars().peekable();
            while let Some(c) = it.next() {
                match it.peek().and_then(|d| d.to_digit(10)).filter(|_| c == '%') {
                    Some(d @ 1..=9) => {
                        it.next();
                        let k = &list.levels[d as usize - 1];
                        let n = count[d as usize - 1].unwrap_or(k.start);
                        text.push_str(&number::format(n, if l.legal { "decimal" } else { &k.fmt }));
                    }
                    _ => text.push(c),
                }
            }
        }
        if text.is_empty() && l.after == After::Nothing {
            return None;
        }
        Some(Label { text, fmt: Rc::new(fmt), after: l.after, align: l.align })
    }

    fn link(&self) -> Option<Rc<str>> {
        self.fields.iter().rev().find_map(|f| f.link.clone())
    }

    fn inlines(&mut self, parent: Node, rel: &Rels, base: &Rc<RunFmt>, out: &mut Vec<Run>, link: Option<&Rc<str>>) {
        for n in elements(parent) {
            match n.tag_name().name() {
                "r" => self.text_run(n, rel, base, out, link),
                "hyperlink" => {
                    let to = attr(n, "id").and_then(|id| rel.get(id)).filter(|r| r.1).map(|r| Rc::from(r.0.as_str()));
                    self.inlines(n, rel, base, out, to.as_ref().or(link));
                }
                "sdt" => {
                    if let Some(c) = child(n, "sdtContent") {
                        self.inlines(c, rel, base, out, link);
                    }
                }
                "fldSimple" => {
                    let code = attr(n, "instr").unwrap_or("");
                    if let Some(kind) = live(code) {
                        // The format of the first run of the stored result.
                        let mut f = (**base).clone();
                        if let Some(r) = n.descendants().find(|n| n.tag_name().name() == "rPr") {
                            self.run_with_style(r, &mut f);
                        }
                        out.push(Run { fmt: Rc::new(f), kind, link: None });
                    } else {
                        self.inlines(n, rel, base, out, link);
                    }
                }
                "ins" | "moveTo" | "smartTag" | "customXml" | "dir" | "bdo" => self.inlines(n, rel, base, out, link),
                "oMath" | "oMathPara" => {
                    self.lost.flatten(n);
                    let text: String = n.descendants().filter(|n| n.is_element() && n.tag_name().name() == "t").filter_map(|n| n.text()).collect();
                    let mut f = (**base).clone();
                    f.font = Rc::from("Cambria Math");
                    f.italic = true;
                    out.push(Run { fmt: Rc::new(f), kind: Kind::Text(text), link: None });
                }
                _ => {}
            }
        }
    }

    fn run_with_style(&self, rpr: Node, f: &mut RunFmt) {
        if let Some(s) = val(rpr, "rStyle") {
            for n in self.chain(s, "character") {
                if let Some(n) = child(n, "rPr") {
                    self.run(n, f);
                }
            }
        }
        self.run(rpr, f);
    }

    fn text_run(&mut self, r: Node, rel: &Rels, base: &Rc<RunFmt>, out: &mut Vec<Run>, link: Option<&Rc<str>>) {
        let fmt = match child(r, "rPr") {
            Some(n) => {
                let mut f = (**base).clone();
                self.run_with_style(n, &mut f);
                Rc::new(f)
            }
            None => base.clone(),
        };
        for n in elements(r) {
            let tag = n.tag_name().name();
            match tag {
                "fldChar" => match attr(n, "fldCharType") {
                    Some("begin") => {
                        if let Some(b) = kid(n, &["ffData", "checkBox"]) {
                            let set = child(b, "checked").map(on).or_else(|| child(b, "default").map(on)).unwrap_or(false);
                            out.push(Run { fmt: fmt.clone(), kind: Kind::Text(if set { "☒" } else { "☐" }.into()), link: None });
                        }
                        self.fields.push(Field { code: String::new(), result: false, link: None, live: false });
                    }
                    Some("separate") => {
                        if let Some(f) = self.fields.last_mut() {
                            f.result = true;
                            if let Some(kind) = live(&f.code) {
                                f.live = true;
                                out.push(Run { fmt: fmt.clone(), kind, link: None });
                            }
                            f.link = target(&f.code);
                        }
                    }
                    Some("end") => {
                        if let Some(f) = self.fields.pop()
                            && !f.result
                            && let Some(kind) = live(&f.code)
                        {
                            out.push(Run { fmt: fmt.clone(), kind, link: None });
                        }
                    }
                    _ => {}
                },
                "instrText" => {
                    if let Some(f) = self.fields.last_mut().filter(|f| !f.result) {
                        f.code.push_str(n.text().unwrap_or(""));
                    }
                }
                "lastRenderedPageBreak" => {
                    if self.in_note.is_none() {
                        self.hints = true;
                        out.push(Run { fmt: fmt.clone(), kind: Kind::Hint, link: None });
                    }
                }
                _ => {
                    if fmt.hidden || self.fields.iter().any(|f| !f.result || f.live) {
                        continue;
                    }
                    let link = link.cloned().or_else(|| self.link());
                    self.piece(n, rel, &fmt, out, link);
                }
            }
        }
    }

    fn piece(&mut self, n: Node, rel: &Rels, fmt: &Rc<RunFmt>, out: &mut Vec<Run>, link: Option<Rc<str>>) {
        let mut push = |fmt: &Rc<RunFmt>, kind: Kind| out.push(Run { fmt: fmt.clone(), kind, link: link.clone() });
        match n.tag_name().name() {
            "t" => {
                let raw = n.text().unwrap_or("");
                // Line ends and tabs typed in the XML count as spaces.
                let keep = n.attributes().any(|a| a.name() == "space" && a.value() == "preserve");
                let mut s: String = raw.chars().map(|c| if matches!(c, '\n' | '\r' | '\t') { ' ' } else { c }).collect();
                if !keep {
                    s = s.trim().to_string();
                }
                if fmt.font.starts_with("Wingdings") || &*fmt.font == "Symbol" || &*fmt.font == "Webdings" {
                    let mut f = (**fmt).clone();
                    let s = symbols(&s, &mut f);
                    push(&Rc::new(f), Kind::Text(s));
                    return;
                }
                if fmt.caps {
                    s = s.to_uppercase();
                } else if fmt.small_caps {
                    // Small capitals: small letters become capitals at four fifths of the size.
                    let mut small = (**fmt).clone();
                    small.size *= 0.8;
                    let small = Rc::new(small);
                    let mut part = String::new();
                    let mut low = false;
                    for c in s.chars() {
                        let l = c.is_lowercase();
                        if l != low && !part.is_empty() {
                            push(if low { &small } else { fmt }, Kind::Text(std::mem::take(&mut part)));
                        }
                        low = l;
                        part.extend(c.to_uppercase());
                    }
                    if !part.is_empty() {
                        push(if low { &small } else { fmt }, Kind::Text(part));
                    }
                    return;
                }
                if !s.is_empty() {
                    push(fmt, Kind::Text(s));
                }
            }
            "tab" => push(fmt, Kind::Tab),
            "ptab" => push(fmt, Kind::MarginTab(attr(n, "alignment").map_or(Align::Left, align))),
            "br" | "cr" => push(
                fmt,
                match attr(n, "type") {
                    Some("page") => Kind::Page,
                    Some("column") => Kind::Column,
                    _ => Kind::Line,
                },
            ),
            "noBreakHyphen" => push(fmt, Kind::Text("\u{2011}".into())),
            "softHyphen" => push(fmt, Kind::Text("\u{ad}".into())),
            "sym" => {
                let code = attr(n, "char").and_then(|c| u32::from_str_radix(c, 16).ok()).and_then(char::from_u32).unwrap_or(' ');
                let mut f = (**fmt).clone();
                if let Some(v) = attr(n, "font") {
                    f.font = Rc::from(v);
                }
                let s = symbols(&code.to_string(), &mut f);
                push(&Rc::new(f), Kind::Text(s));
            }
            "footnoteReference" | "endnoteReference" => {
                let foot = n.tag_name().name() == "footnoteReference";
                let c = if foot { &mut self.note_numbers.0 } else { &mut self.note_numbers.1 };
                *c += 1;
                let mark = number::format(*c, if foot { &self.note_formats.0 } else { &self.note_formats.1 });
                let key = format!("{}{}", if foot { "footnote" } else { "endnote" }, attr(n, "id").unwrap_or(""));
                push(fmt, Kind::Note(Rc::from(key.as_str()), mark));
            }
            "footnoteRef" | "endnoteRef" => {
                if let Some(k) = &self.in_note {
                    push(fmt, Kind::Note(Rc::from(k.as_str()), String::new()));
                }
            }
            "drawing" => {
                let k = self.drawing(n, rel);
                if let Some(k) = k {
                    push(fmt, k);
                }
            }
            "pict" | "object" => {
                let k = self.vml(n, rel);
                if let Some(k) = k {
                    push(fmt, k);
                }
            }
            "AlternateContent" => {
                for c in choice(n).iter().flat_map(|c| elements(*c)).collect::<Vec<_>>() {
                    self.piece(c, rel, fmt, out, link.clone());
                }
            }
            _ => {}
        }
    }

    fn image(&mut self, id: &str, rel: &Rels) -> Option<usize> {
        let (path, false) = rel.get(id)? else { return None };
        if let Some(i) = self.loaded.get(path) {
            return *i;
        }
        let found = self.pkg.bytes(path).and_then(Picture::load).map(|p| {
            self.images.push(p);
            self.images.len() - 1
        });
        self.loaded.insert(path.clone(), found);
        found
    }

    fn drawing(&mut self, n: Node, rel: &Rels) -> Option<Kind> {
        let d = elements(n).next()?;
        let ext = child(d, "extent")?;
        let (w, h) = (emu(attr(ext, "cx")), emu(attr(ext, "cy")));
        let data = kid(d, &["graphic", "graphicData"])?;
        let shape = elements(data).find_map(|s| self.shape(s, rel, w, h)).unwrap_or(Shape { w, h, turn: 0.0, what: What::Group(Vec::new()) });
        if d.tag_name().name() == "inline" {
            return Some(Kind::Shape(Rc::new(shape)));
        }
        let place = |name: &str| {
            let Some(p) = child(d, name) else { return Place::At(From::Column, 0.0) };
            let from = match attr(p, "relativeFrom").unwrap_or("") {
                "page" | "leftMargin" | "topMargin" | "outsideMargin" => From::Page,
                "margin" | "insideMargin" | "rightMargin" | "bottomMargin" => From::Margin,
                "paragraph" | "line" => From::Paragraph,
                _ => From::Column,
            };
            if let Some(a) = child(p, "align").and_then(|a| a.text()) {
                return Place::Align(
                    from,
                    match a.trim() {
                        "center" => Align::Center,
                        "right" | "bottom" | "outside" => Align::Right,
                        _ => Align::Left,
                    },
                );
            }
            if let Some(v) = elements(p).find(|e| e.tag_name().name().starts_with("pctPos")).and_then(|e| e.text()?.trim().parse::<f32>().ok()) {
                return Place::Middle(from, v / 100_000.0);
            }
            Place::At(from, emu(child(p, "posOffset").and_then(|o| o.text()).map(str::trim)))
        };
        let wrap = elements(d)
            .find_map(|e| match e.tag_name().name() {
                "wrapNone" => Some(Wrap::None),
                "wrapSquare" | "wrapTight" | "wrapThrough" => Some(Wrap::Square),
                "wrapTopAndBottom" => Some(Wrap::TopBottom),
                _ => None,
            })
            .unwrap_or(Wrap::None);
        Some(Kind::Float(Rc::new(Float {
            shape,
            x: place("positionH"),
            y: place("positionV"),
            wrap,
            dist: ["distT", "distR", "distB", "distL"].map(|k| emu(attr(d, k))),
            behind: attr(d, "behindDoc").is_some_and(|v| v == "1" || v == "true"),
        })))
    }

    /// The colour named by an element, and its opacity.
    fn fill(&self, n: Node) -> Option<(Rgb, f32)> {
        let c = elements(n).next()?;
        let mut rgb = match c.tag_name().name() {
            "srgbClr" => parse_color(attr(c, "val")?)?,
            "sysClr" => parse_color(attr(c, "lastClr")?)?,
            "schemeClr" => *self.colors.get(attr(c, "val")?)?,
            "prstClr" => match attr(c, "val")? {
                "white" => [255; 3],
                "red" => [255, 0, 0],
                "blue" => [0, 0, 255],
                "green" => [0, 128, 0],
                "yellow" => [255, 255, 0],
                "gray" | "grey" => [128; 3],
                _ => [0; 3],
            },
            _ => return None,
        };
        let mut alpha = 1.0;
        for m in elements(c) {
            let v = attr(m, "val").and_then(|v| v.parse::<f32>().ok()).unwrap_or(0.0) / 100_000.0;
            let each = |rgb: Rgb, f: &dyn Fn(f32) -> f32| rgb.map(|c| f(c as f32 / 255.0).clamp(0.0, 1.0).mul_add(255.0, 0.5) as u8);
            // Luminance is changed on the lightness of the colour, not on each part.
            let light = |rgb: Rgb, f: &dyn Fn(f32) -> f32| {
                let c = rgb.map(|c| c as f32 / 255.0);
                let (max, min) = (c[0].max(c[1]).max(c[2]), c[0].min(c[1]).min(c[2]));
                let l = (max + min) / 2.0;
                let to = f(l).clamp(0.0, 1.0);
                let sat = if max == min { 0.0 } else { (max - min) / (1.0 - (2.0 * l - 1.0).abs()).max(0.001) };
                let chroma = (1.0 - (2.0 * to - 1.0).abs()) * sat;
                let span = max - min;
                c.map(|v| {
                    let k = if span > 0.0 { (v - min) / span } else { 0.0 };
                    ((to - chroma / 2.0 + k * chroma).clamp(0.0, 1.0) * 255.0 + 0.5) as u8
                })
            };
            match m.tag_name().name() {
                "lumMod" => rgb = light(rgb, &|c| c * v),
                "lumOff" => rgb = light(rgb, &|c| c + v),
                "shade" => rgb = each(rgb, &|c| (c.powf(2.2) * v).powf(1.0 / 2.2)),
                "tint" => rgb = each(rgb, &|c| (1.0 - (1.0 - c.powf(2.2)) * v).powf(1.0 / 2.2)),
                "alpha" => alpha = v,
                _ => {}
            }
        }
        Some((rgb, alpha))
    }

    fn paint(&self, n: Node) -> Option<Paint> {
        if let Some(f) = child(n, "solidFill") {
            return self.fill(f).map(|(c, a)| Paint::Flat(c, a));
        }
        let g = child(n, "gradFill")?;
        let mut stops: Vec<(f32, Rgb, f32)> = child(g, "gsLst")
            .iter()
            .flat_map(|l| elements(*l))
            .filter_map(|s| self.fill(s).map(|(c, a)| (attr(s, "pos").and_then(|p| p.parse::<f32>().ok()).unwrap_or(0.0) / 100_000.0, c, a)))
            .collect();
        stops.sort_by(|a, b| a.0.total_cmp(&b.0));
        let angle = child(g, "lin").and_then(|l| attr(l, "ang")).and_then(|a| a.parse::<f32>().ok()).unwrap_or(5_400_000.0) / 60000.0;
        (!stops.is_empty()).then_some(Paint::Blend(angle, stops))
    }

    fn border_of(&self, n: Option<Node>, style: Option<Node>) -> Option<Border> {
        if n.is_some_and(|l| child(l, "noFill").is_some()) {
            return None;
        }
        let own = n.and_then(|l| child(l, "solidFill").and_then(|f| self.fill(f)).or_else(|| self.fill(elements(kid(l, &["gradFill", "gsLst"])?).next()?)));
        let color = own.or_else(|| style.and_then(|s| child(s, "lnRef")).filter(|f| attr(*f, "idx") != Some("0")).and_then(|f| self.fill(f)))?.0;
        Some(Border {
            width: n.and_then(|l| attr(l, "w")).map_or(0.75, |w| emu(Some(w))).max(0.1),
            space: 0.0,
            color,
            kind: match n.and_then(|l| val(l, "prstDash")) {
                Some("solid") | None => BorderKind::Single,
                Some("dot" | "sysDot") => BorderKind::Dotted,
                Some(_) => BorderKind::Dashed,
            },
        })
    }

    fn shape(&mut self, n: Node, rel: &Rels, w: f32, h: f32) -> Option<Shape> {
        let pr = child(n, "spPr").or_else(|| child(n, "grpSpPr"));
        let x = pr.and_then(|p| child(p, "xfrm"));
        let turn = x.and_then(|x| attr(x, "rot")).and_then(|r| r.parse::<f32>().ok()).unwrap_or(0.0) / 60000.0;
        let flag = |k: &str| x.and_then(|x| attr(x, k)).is_some_and(|v| v == "1" || v == "true");
        match n.tag_name().name() {
            "pic" => {
                let fill = child(n, "blipFill")?;
                let blip = child(fill, "blip")?;
                let id = attr(blip, "embed").and_then(|id| self.image(id, rel))?;
                let crop = child(fill, "srcRect").map_or([0.0; 4], |c| ["t", "r", "b", "l"].map(|k| attr(c, k).and_then(|v| v.parse::<f32>().ok()).unwrap_or(0.0) / 100_000.0));
                Some(Shape { w, h, turn, what: What::Image { id, crop } })
            }
            // The shapes of a diagram have the same parts under other names.
            "wsp" | "sp" | "cxnSp" => {
                let geo = pr.and_then(|p| child(p, "prstGeom"));
                let mut outline = pr
                    .and_then(|p| child(p, "custGeom"))
                    .and_then(|g| geometry::custom(g, w, h))
                    .unwrap_or_else(|| geometry::preset(geo.and_then(|g| attr(g, "prst")).unwrap_or("rect"), geo, w, h));
                if flag("flipH") {
                    outline.mirror(w);
                }
                if flag("flipV") {
                    outline.flip(h);
                }
                let style = child(n, "style");
                let fill = if outline.open || pr.is_some_and(|p| child(p, "noFill").is_some()) {
                    None
                } else {
                    pr.and_then(|p| self.paint(p))
                        .or_else(|| style.and_then(|s| child(s, "fillRef")).filter(|f| attr(*f, "idx") != Some("0")).and_then(|f| self.fill(f)).map(|(c, a)| Paint::Flat(c, a)))
                };
                let ln = pr.and_then(|p| child(p, "ln"));
                let line = self.border_of(ln, style);
                let head = |k: &str| ln.and_then(|l| child(l, k)).and_then(|h| attr(h, "type")).is_some_and(|t| t != "none");
                let body = child(n, "bodyPr").or_else(|| kid(n, &["txBody", "bodyPr"]));
                let inset = ["tIns", "rIns", "bIns", "lIns"].map(|k| body.and_then(|b| attr(b, k)).map(|v| emu(Some(v))));
                let inset = [inset[0].unwrap_or(3.6), inset[1].unwrap_or(7.2), inset[2].unwrap_or(3.6), inset[3].unwrap_or(7.2)];
                let anchor = match body.and_then(|b| attr(b, "anchor")) {
                    Some("ctr") => VAlign::Center,
                    Some("b") => VAlign::Bottom,
                    _ => VAlign::Top,
                };
                let turned = match body.and_then(|b| attr(b, "vert")) {
                    Some("vert270") => 270.0,
                    Some("vert" | "eaVert") => 90.0,
                    _ => 0.0,
                };
                let color = style.and_then(|s| child(s, "fontRef")).and_then(|f| self.fill(f)).map(|c| c.0);
                let text = if let Some(t) = kid(n, &["txbx", "txbxContent"]) {
                    let mut base = self.defaults();
                    base.run.color = color.or(base.run.color);
                    self.blocks(t, rel, &base)
                } else if let Some(t) = child(n, "txBody") {
                    self.slide_text(t, color)
                } else {
                    Vec::new()
                };
                let body = Body { outline: Rc::new(outline), fill: fill.map(Rc::new), line, heads: (head("headEnd"), head("tailEnd")), text, inset, valign: anchor, turned };
                Some(Shape { w, h, turn, what: What::Box(body) })
            }
            "wgp" | "grpSp" | "wpc" | "spTree" | "lockedCanvas" => {
                let g = |tag: &str, k: &str| x.and_then(|x| child(x, tag)).and_then(|e| attr(e, k)).map(|v| emu(Some(v)));
                let (ox, oy) = (g("chOff", "x").unwrap_or(0.0), g("chOff", "y").unwrap_or(0.0));
                let (cw, ch) = (g("chExt", "cx").filter(|v| *v > 0.0).unwrap_or(w).max(0.01), g("chExt", "cy").filter(|v| *v > 0.0).unwrap_or(h).max(0.01));
                let (kx, ky) = (w / cw, h / ch);
                let mut parts = Vec::new();
                for c in elements(n) {
                    if matches!(c.tag_name().name(), "graphicFrame") {
                        self.lost.skip(c);
                        continue;
                    }
                    let Some(x) = elements(c).find_map(|p| child(p, "xfrm")) else { continue };
                    let g = |tag: &str, k: &str| child(x, tag).and_then(|e| attr(e, k)).map_or(0.0, |v| emu(Some(v)));
                    if let Some(s) = self.shape(c, rel, g("ext", "cx") * kx, g("ext", "cy") * ky) {
                        parts.push(((g("off", "x") - ox) * kx, (g("off", "y") - oy) * ky, s));
                    }
                }
                Some(Shape { w, h, turn, what: What::Group(parts) })
            }
            // Word keeps the drawing of a diagram next to its data.
            "relIds" => {
                let part = rel.values().filter(|r| !r.1 && r.0.contains("diagrams/drawing")).map(|r| r.0.clone()).collect::<Vec<_>>();
                let data = attr(n, "dm").and_then(|id| rel.get(id)).map(|r| r.0.clone())?;
                let digits = |s: &str| s.rsplit('/').next().unwrap_or("").chars().filter(char::is_ascii_digit).collect::<String>();
                let path = part.iter().find(|p| digits(p) == digits(&data)).or(part.first())?.clone();
                let text = self.pkg.text(&path)?;
                let tree = xml::parse(&text).ok()?;
                let own = rels(&mut self.pkg, &path);
                let t = child(tree.root_element(), "spTree")?;
                self.shape(t, &own, w, h)
            }
            "chart" => {
                self.lost.skip(n);
                None
            }
            _ => None,
        }
    }

    /// Text written as on a slide, in the shapes of a diagram.
    fn slide_text(&self, t: Node, color: Option<Rgb>) -> Vec<Item> {
        let mut out = Vec::new();
        for p in elements(t).filter(|n| n.tag_name().name() == "p") {
            let ppr = child(p, "pPr");
            let mut fmt = ParaFmt { align: ppr.and_then(|n| attr(n, "algn")).map_or(Align::Left, |a| if a == "ctr" { Align::Center } else if a == "r" { Align::Right } else { Align::Left }), ..Default::default() };
            if let Some(v) = ppr.and_then(|n| kid(n, &["lnSpc", "spcPct"])).and_then(|n| attr(n, "val")).and_then(|v| v.parse::<f32>().ok()) {
                fmt.line = Line::Auto(v / 100_000.0);
            }
            if let Some(v) = ppr.and_then(|n| kid(n, &["spcAft", "spcPct"])).and_then(|n| attr(n, "val")).and_then(|v| v.parse::<f32>().ok()) {
                fmt.after = v / 100_000.0 * 10.0;
            }
            let format = |r: Node| {
                let mut f = RunFmt { size: 18.0, font: self.fonts.1.clone().unwrap_or_else(|| Rc::from("Calibri")), color, ..Default::default() };
                if let Some(n) = child(r, "rPr").or_else(|| child(r, "endParaRPr")) {
                    if let Some(z) = attr(n, "sz").and_then(|v| v.parse::<f32>().ok()) {
                        f.size = z / 100.0;
                    }
                    f.bold = attr(n, "b") == Some("1");
                    f.italic = attr(n, "i") == Some("1");
                    if let Some(c) = child(n, "solidFill").and_then(|s| self.fill(s)) {
                        f.color = Some(c.0);
                    }
                    if let Some(l) = child(n, "latin").and_then(|l| attr(l, "typeface")).filter(|t| !t.starts_with('+')) {
                        f.font = Rc::from(l);
                    }
                }
                Rc::new(f)
            };
            let mut runs = Vec::new();
            for r in elements(p) {
                match r.tag_name().name() {
                    "r" => runs.push(Run { fmt: format(r), kind: Kind::Text(child(r, "t").and_then(|t| t.text()).unwrap_or("").to_string()), link: None }),
                    "br" => runs.push(Run { fmt: format(r), kind: Kind::Line, link: None }),
                    _ => {}
                }
            }
            let mark = runs.last().map_or_else(|| format(p), |r| r.fmt.clone());
            out.push(Item::Para(Para { fmt, runs, label: None, mark }));
        }
        out
    }

    /// Text boxes start again from the defaults of the document.
    fn defaults(&self) -> Base {
        let mut b = Base::default();
        let root = self.styles.values().next().and_then(|s| s.node.parent());
        if let Some(d) = root.and_then(|r| child(r, "docDefaults")) {
            if let Some(p) = kid(d, &["rPrDefault", "rPr"]) {
                self.run(p, &mut b.run);
            }
            if let Some(p) = kid(d, &["pPrDefault", "pPr"]) {
                self.para(p, &mut b.para);
            }
        }
        b
    }

    /// The drawings of Word 2007 and before.
    fn vml(&mut self, n: Node, rel: &Rels) -> Option<Kind> {
        let s = elements(n).find(|s| VML.contains(&s.tag_name().name()))?;
        let css = css(s);
        let shape = self.vml_shape(s, rel, 1.0, 1.0)?;
        if css.get("position") != Some(&"absolute") {
            return Some(Kind::Shape(Rc::new(shape)));
        }
        let from = |k: &str, d: From| match css.get(k) {
            Some(&"page") => From::Page,
            Some(&"margin") => From::Margin,
            _ => d,
        };
        let (fx, fy) = (from("mso-position-horizontal-relative", From::Column), from("mso-position-vertical-relative", From::Paragraph));
        let side = |k: &str| match css.get(k) {
            Some(&"center") => Some(Align::Center),
            Some(&"right" | &"bottom") => Some(Align::Right),
            Some(&"left" | &"top") => Some(Align::Left),
            _ => None,
        };
        let wrap = match s.descendants().find(|n| n.tag_name().name() == "wrap").and_then(|n| attr(n, "type")) {
            Some("square" | "tight" | "through") => Wrap::Square,
            Some("topAndBottom") => Wrap::TopBottom,
            _ => Wrap::None,
        };
        let d = |k: &str, d: f32| css.get(k).and_then(|v| length(v)).unwrap_or(d);
        let (left, top) = (d("margin-left", 0.0) + d("left", 0.0), d("margin-top", 0.0) + d("top", 0.0));
        Some(Kind::Float(Rc::new(Float {
            shape,
            x: side("mso-position-horizontal").map_or(Place::At(fx, left), |a| Place::Align(fx, a)),
            y: side("mso-position-vertical").map_or(Place::At(fy, top), |a| Place::Align(fy, a)),
            wrap,
            dist: [d("mso-wrap-distance-top", 0.0), d("mso-wrap-distance-right", 9.0), d("mso-wrap-distance-bottom", 0.0), d("mso-wrap-distance-left", 9.0)],
            behind: css.get("z-index").is_some_and(|z| z.starts_with('-')),
        })))
    }

    /// `kx` and `ky` turn the units of a group into points.
    fn vml_shape(&mut self, s: Node, rel: &Rels, kx: f32, ky: f32) -> Option<Shape> {
        let css = css(s);
        let len = |k: &str, unit: f32| css.get(k).and_then(|v| v.parse::<f32>().ok().map(|v| v * unit).or_else(|| length(v)));
        let (w, h) = (len("width", kx).unwrap_or(0.0), len("height", ky).unwrap_or(0.0));
        let turn = css.get("rotation").and_then(|r| r.trim_end_matches("fd").parse::<f32>().ok().map(|v| if r.ends_with("fd") { v / 65536.0 } else { v })).unwrap_or(0.0);
        if s.tag_name().name() == "group" {
            let pair = |k: &str, d: f32| {
                let v: Vec<f32> = attr(s, k).unwrap_or("").split(',').filter_map(|v| v.trim().parse().ok()).collect();
                (v.first().copied().unwrap_or(d), v.get(1).copied().unwrap_or(d))
            };
            let ((cw, ch), (ox, oy)) = (pair("coordsize", 1000.0), pair("coordorigin", 0.0));
            let (kx, ky) = (w / cw.max(0.001), h / ch.max(0.001));
            let mut parts = Vec::new();
            for c in elements(s).filter(|c| VML.contains(&c.tag_name().name())) {
                let css = self::css(c);
                let at = |k: &str| css.get(k).and_then(|v| v.parse::<f32>().ok()).unwrap_or(0.0);
                let mut at = (at("left"), at("top"));
                if let Some(f) = attr(c, "from").filter(|_| c.tag_name().name() == "line") {
                    let v: Vec<f32> = f.split(',').filter_map(|v| v.trim().parse().ok()).collect();
                    let t: Vec<f32> = attr(c, "to").unwrap_or("").split(',').filter_map(|v| v.trim().parse().ok()).collect();
                    if let ([a, b], [x, y]) = (v.as_slice(), t.as_slice()) {
                        at = (a.min(*x), b.min(*y));
                    }
                }
                if let Some(p) = self.vml_shape(c, rel, kx, ky) {
                    parts.push(((at.0 - ox) * kx, (at.1 - oy) * ky, p));
                }
            }
            return Some(Shape { w, h, turn, what: What::Group(parts) });
        }
        if let Some(i) = elements(s).find(|n| n.tag_name().name() == "imagedata") {
            let crop = ["croptop", "cropright", "cropbottom", "cropleft"].map(|k| attr(i, k).map_or(0.0, |v| v.strip_suffix('f').map_or_else(|| v.parse().unwrap_or(0.0), |v| v.parse::<f32>().unwrap_or(0.0) / 65536.0)));
            return Some(Shape { w, h, turn, what: What::Image { id: self.image(attr(i, "id")?, rel)?, crop } });
        }
        if attr(s, "type") == Some("#_x0000_t75") {
            return None;
        }
        let mut inset = [3.6, 7.2, 3.6, 7.2];
        let mut turned = 0.0;
        let mut text = Vec::new();
        if let Some(b) = child(s, "textbox") {
            if let Some(v) = attr(b, "inset") {
                for (v, i) in v.split(',').zip([3, 0, 1, 2]) {
                    inset[i] = length(v.trim()).unwrap_or(inset[i]);
                }
            }
            let css = self::css(b);
            if css.get("layout-flow") == Some(&"vertical") {
                turned = if css.get("mso-layout-flow-alt") == Some(&"bottom-to-top") { 270.0 } else { 90.0 };
            }
            if let Some(t) = child(b, "txbxContent") {
                let base = self.defaults();
                text = self.blocks(t, rel, &base);
            }
        }
        let flag = |k: &str| !matches!(attr(s, k), Some("f" | "false"));
        let hex = |k: &str| attr(s, k).and_then(|c| parse_color(c.split_whitespace().next()?.trim_start_matches('#')));
        let kind = attr(s, "spt").or_else(|| attr(s, "type").and_then(|t| t.rsplit("_t").next())).unwrap_or("");
        let mut line = s.tag_name().name() == "line" || matches!(kind, "20" | "32");
        let name = match (s.tag_name().name(), kind) {
            ("oval", _) | (_, "3") => "ellipse",
            ("roundrect", _) | (_, "2") => "roundRect",
            (_, "33") => "bentConnector2",
            (_, "34") => "bentConnector3",
            (_, "38") => "curvedConnector3",
            (_, "4") => "diamond",
            (_, "5") => "triangle",
            (_, "6") => "rtTriangle",
            (_, "7") => "parallelogram",
            (_, "9") => "hexagon",
            (_, "12") => "star5",
            (_, "13") => "rightArrow",
            (_, "15") => "homePlate",
            (_, "55") => "chevron",
            (_, "61") => "wedgeRectCallout",
            (_, "62") => "wedgeRoundRectCallout",
            (_, "66") => "leftArrow",
            (_, "67") => "downArrow",
            (_, "68") => "upArrow",
            (_, "69") => "leftRightArrow",
            (_, "70") => "upDownArrow",
            (_, "87") => "leftBrace",
            (_, "88") => "rightBrace",
            _ if line => "line",
            _ => "rect",
        };
        let (mut w, mut h) = (w, h);
        let mut up = css.get("flip").is_some_and(|f| *f == "x" || *f == "y");
        if s.tag_name().name() == "line" {
            let ends = |k: &str| -> Option<(f32, f32)> {
                let (a, b) = attr(s, k)?.split_once(',')?;
                let unit = |v: &str, k: f32| v.trim().parse::<f32>().ok().map(|v| v * k).or_else(|| length(v.trim()));
                Some((unit(a, kx)?, unit(b, ky)?))
            };
            if let (Some(a), Some(b)) = (ends("from"), ends("to")) {
                (w, h) = ((a.0 - b.0).abs(), (a.1 - b.1).abs());
                up = (b.0 - a.0) * (b.1 - a.1) < 0.0;
            }
            line = true;
        }
        let pair = |k: &str, d: f32| {
            let v: Vec<f32> = attr(s, k).unwrap_or("").split(',').filter_map(|v| v.trim().parse().ok()).collect();
            (v.first().copied().unwrap_or(d), v.get(1).copied().unwrap_or(d))
        };
        let drawn = attr(s, "path").filter(|p| !p.contains('@') && s.tag_name().name() == "shape").and_then(|p| geometry::old(p, pair("coordsize", 1000.0), pair("coordorigin", 0.0), w, h));
        let mut outline = drawn.unwrap_or_else(|| geometry::preset(name, None, w, h));
        if line && up {
            outline.flip(h);
        }
        let opacity = child(s, "fill").and_then(|f| attr(f, "opacity")).map_or(1.0, |v| v.strip_suffix('f').map_or_else(|| v.parse().unwrap_or(1.0), |v| v.parse::<f32>().unwrap_or(65536.0) / 65536.0));
        let fill = (flag("filled") && !outline.open).then(|| Rc::new(Paint::Flat(hex("fillcolor").unwrap_or([255; 3]), opacity)));
        let head = |k: &str| child(s, "stroke").and_then(|n| attr(n, k)).is_some_and(|v| v != "none");
        let dash = child(s, "stroke").and_then(|n| attr(n, "dashstyle"));
        let border = flag("stroked").then(|| Border {
            width: attr(s, "strokeweight").and_then(|v| length(v)).unwrap_or(0.75).max(0.1),
            space: 0.0,
            color: hex("strokecolor").unwrap_or([0; 3]),
            kind: match dash {
                None | Some("solid") => BorderKind::Single,
                Some(d) if d.contains("dot") && !d.contains("dash") || d == "1 1" => BorderKind::Dotted,
                Some(_) => BorderKind::Dashed,
            },
        });
        let valign = match css.get("v-text-anchor") {
            Some(&"middle") => VAlign::Center,
            Some(&"bottom") => VAlign::Bottom,
            _ => VAlign::Top,
        };
        let body = Body { outline: Rc::new(outline), fill, line: border, heads: (head("startarrow"), head("endarrow")), text, inset, valign, turned };
        Some(Shape { w, h, turn, what: What::Box(body) })
    }

    fn table(&mut self, t: Node, rel: &Rels, base: &Base) -> Option<Table> {
        let pr = child(t, "tblPr");
        let style = pr.and_then(|p| val(p, "tblStyle")).filter(|s| self.styles.contains_key(s)).or(self.default_table).unwrap_or("");
        let chain = self.chain(style, "table");
        let mut out = Table {
            grid: child(t, "tblGrid").iter().flat_map(|g| elements(*g)).filter(|c| c.tag_name().name() == "gridCol").map(|c| twa(c, "w").unwrap_or(0.0)).collect(),
            indent: 0.0,
            align: Align::Left,
            rows: Vec::new(),
            borders: [None; 6],
            margins: [0.0, 5.4, 0.0, 5.4],
            spacing: 0.0,
            fixed: false,
            rtl: false,
            float: None,
        };
        let mut look = (true, true, false, false, true, false);
        let (mut row_band, mut col_band) = (1usize, 1usize);
        for p in chain.iter().filter_map(|n| child(*n, "tblPr")).chain(pr) {
            for n in elements(p) {
                match n.tag_name().name() {
                    "tblInd" => out.indent = twa(n, "w").unwrap_or(0.0),
                    "jc" => out.align = attr(n, "val").map_or(Align::Left, align),
                    "tblBorders" => edges(n, &mut out.borders),
                    "tblCellMar" => {
                        for (i, k) in [["top", "top"], ["right", "end"], ["bottom", "bottom"], ["left", "start"]].iter().enumerate() {
                            if let Some(v) = child(n, k[0]).or_else(|| child(n, k[1])).and_then(|m| twa(m, "w")) {
                                out.margins[i] = v;
                            }
                        }
                    }
                    "tblCellSpacing" => out.spacing = twa(n, "w").unwrap_or(0.0),
                    "tblLayout" => out.fixed = attr(n, "type") == Some("fixed"),
                    "bidiVisual" => out.rtl = on(n),
                    "tblStyleRowBandSize" => row_band = attr(n, "val").and_then(|v| v.parse().ok()).unwrap_or(1).max(1),
                    "tblStyleColBandSize" => col_band = attr(n, "val").and_then(|v| v.parse().ok()).unwrap_or(1).max(1),
                    "tblLook" => {
                        let bits = attr(n, "val").and_then(|v| u32::from_str_radix(v, 16).ok()).unwrap_or(0);
                        let f = |k: &str, bit: u32| attr(n, k).map_or(bits & bit != 0, |v| v == "1" || v == "true");
                        look = (f("firstRow", 0x20), f("firstColumn", 0x80), f("lastRow", 0x40), f("lastColumn", 0x100), !f("noHBand", 0x200), !f("noVBand", 0x400));
                    }
                    "tblpPr" => {
                        let from = |k: &str, d: From| match attr(n, k) {
                            Some("page") => From::Page,
                            Some("margin") => From::Margin,
                            _ => d,
                        };
                        let (fx, fy) = (from("horzAnchor", From::Column), from("vertAnchor", From::Paragraph));
                        let x = attr(n, "tblpXSpec").map_or(Place::At(fx, twa(n, "tblpX").unwrap_or(0.0)), |a| Place::Align(fx, align(a)));
                        let y = match attr(n, "tblpYSpec") {
                            Some("center") => Place::Align(fy, Align::Center),
                            Some("bottom") => Place::Align(fy, Align::Right),
                            Some("top") => Place::Align(fy, Align::Left),
                            _ => Place::At(fy, twa(n, "tblpY").unwrap_or(0.0)),
                        };
                        let g = |k: &str| twa(n, k).unwrap_or(0.0);
                        out.float = Some((x, y, [g("topFromText"), g("rightFromText"), g("bottomFromText"), g("leftFromText")]));
                    }
                    _ => {}
                }
            }
        }
        let rows: Vec<Node> = {
            let mut v = Vec::new();
            fn gather<'x, 'y>(n: Node<'x, 'y>, v: &mut Vec<Node<'x, 'y>>) {
                for r in elements(n) {
                    match r.tag_name().name() {
                        "tr" => v.push(r),
                        "sdt" | "sdtContent" | "ins" | "customXml" => gather(r, v),
                        _ => {}
                    }
                }
            }
            gather(t, &mut v);
            v
        };
        let parts: HashMap<&str, Node> =
            chain.iter().flat_map(|n| elements(*n)).filter(|n| n.tag_name().name() == "tblStylePr").filter_map(|n| Some((attr(n, "type")?, n))).collect();
        let mut cell_base = base.clone();
        for n in &chain {
            if let Some(p) = child(*n, "pPr") {
                self.para(p, &mut cell_base.para);
            }
            if let Some(p) = child(*n, "rPr") {
                self.run(p, &mut cell_base.run);
            }
        }
        let heads = rows.iter().take_while(|r| kid(**r, &["trPr", "tblHeader"]).is_some_and(on)).count().max(1);
        let count = rows.len();
        let columns = out.grid.len();
        for (y, r) in rows.iter().enumerate() {
            let trpr = child(*r, "trPr");
            if trpr.is_some_and(|p| child(p, "del").is_some()) {
                continue;
            }
            let cells: Vec<Node> = {
                let mut v = Vec::new();
                fn gather<'x, 'y>(n: Node<'x, 'y>, v: &mut Vec<Node<'x, 'y>>) {
                    for c in elements(n) {
                        match c.tag_name().name() {
                            "tc" => v.push(c),
                            "sdt" | "sdtContent" | "ins" | "customXml" => gather(c, v),
                            _ => {}
                        }
                    }
                }
                gather(*r, &mut v);
                v
            };
            let mut row = Row {
                cells: Vec::new(),
                height: trpr.and_then(|p| child(p, "trHeight")).and_then(|h| {
                    let v = twa(h, "val")?;
                    Some(if attr(h, "hRule") == Some("exact") { Line::Exactly(v) } else { Line::AtLeast(v) })
                }),
                header: trpr.and_then(|p| child(p, "tblHeader")).is_some_and(on),
                whole: trpr.and_then(|p| child(p, "cantSplit")).is_some_and(on),
                borders: kid(*r, &["tblPrEx", "tblBorders"]).map(|n| {
                    let mut b = out.borders;
                    edges(n, &mut b);
                    b
                }),
                skip: trpr.and_then(|p| val(p, "gridBefore")).and_then(|v| v.parse().ok()).unwrap_or(0),
            };
            let mut x = row.skip;
            let last = cells.len();
            for (i, c) in cells.iter().enumerate() {
                let tcpr = child(*c, "tcPr");
                let span = tcpr.and_then(|p| val(p, "gridSpan")).and_then(|v| v.parse::<usize>().ok()).unwrap_or(1).clamp(1, 100);
                let mut names: Vec<&str> = vec!["wholeTable"];
                let (first_row, last_row) = (look.0 && y < heads, look.2 && y + 1 == count);
                let (first_col, last_col) = (look.1 && i == 0, look.3 && (i + 1 == last || x + span >= columns.max(1) && columns > 0));
                if look.5 && !first_col && !last_col {
                    names.push(if (x - usize::from(look.1).min(x)) / col_band % 2 == 0 { "band1Vert" } else { "band2Vert" });
                }
                if look.4 && !first_row && !last_row {
                    names.push(if (y - usize::from(look.0)) / row_band % 2 == 0 { "band1Horz" } else { "band2Horz" });
                }
                for (yes, n) in [
                    (first_col, "firstCol"),
                    (last_col, "lastCol"),
                    (first_row, "firstRow"),
                    (last_row, "lastRow"),
                    (first_row && first_col, "nwCell"),
                    (first_row && last_col, "neCell"),
                    (last_row && first_col, "swCell"),
                    (last_row && last_col, "seCell"),
                ] {
                    if yes {
                        names.push(n);
                    }
                }
                let mut b = cell_base.clone();
                let mut cell = Cell { span, merge: Merge::None, width: None, borders: [None; 4], shade: None, margins: [None; 4], valign: VAlign::Top, turned: 0.0, items: Vec::new() };
                let mut inside: [Edge; 6] = [None; 6];
                let style_tc = chain.iter().filter_map(|n| child(*n, "tcPr"));
                for p in style_tc {
                    cell_props(p, &mut cell, &mut inside);
                }
                for n in names.iter().filter_map(|n| parts.get(n)) {
                    if let Some(p) = child(*n, "pPr") {
                        self.para(p, &mut b.para);
                    }
                    if let Some(p) = child(*n, "rPr") {
                        self.run(p, &mut b.run);
                    }
                    let mut own: [Edge; 6] = [None; 6];
                    if let Some(p) = child(*n, "tblPr").and_then(|p| child(p, "tblBorders")) {
                        edges(p, &mut own);
                    }
                    if let Some(p) = child(*n, "tcPr") {
                        cell_props(p, &mut cell, &mut own);
                    }
                    // The inner lines of a part of the table, seen from one cell.
                    let kind = attr(*n, "type").unwrap_or("");
                    let row_part = matches!(kind, "firstRow" | "lastRow" | "band1Horz" | "band2Horz");
                    let col_part = matches!(kind, "firstCol" | "lastCol" | "band1Vert" | "band2Vert");
                    if row_part && let Some(v) = own[5] {
                        if i > 0 {
                            cell.borders[1] = Some(v);
                        }
                        if i + 1 < last {
                            cell.borders[3] = Some(v);
                        }
                    }
                    if col_part && let Some(h) = own[4] {
                        if y > 0 {
                            cell.borders[0] = Some(h);
                        }
                        if y + 1 < count {
                            cell.borders[2] = Some(h);
                        }
                    }
                    for k in 0..4 {
                        // The outer edges of a row or column part only touch its ends.
                        let end = match k {
                            1 => !row_part || i == 0,
                            3 => !row_part || i + 1 == last,
                            0 => !col_part || y == 0,
                            _ => !col_part || y + 1 == count,
                        };
                        if own[k].is_some() && end {
                            cell.borders[k] = own[k];
                        }
                    }
                }
                if let Some(p) = tcpr {
                    let mut own: [Edge; 6] = [None; 6];
                    cell_props(p, &mut cell, &mut own);
                    for k in 0..4 {
                        if own[k].is_some() {
                            cell.borders[k] = own[k];
                        }
                    }
                }
                cell.items = self.blocks(*c, rel, &b);
                x += span;
                row.cells.push(cell);
            }
            if y == 0 && look.0 && parts.get("firstRow").is_some_and(|p| kid(*p, &["trPr", "tblHeader"]).is_some_and(on)) {
                row.header = true;
            }
            if !row.cells.is_empty() {
                out.rows.push(row);
            }
        }
        (!out.rows.is_empty()).then_some(out)
    }
}

/// Reads a set of borders: top, left, bottom, right, inside horizontal, inside vertical.
fn edges(n: Node, out: &mut [Edge; 6]) {
    for b in elements(n) {
        let i = match b.tag_name().name() {
            "top" => 0,
            "left" | "start" => 1,
            "bottom" => 2,
            "right" | "end" => 3,
            "insideH" => 4,
            "insideV" => 5,
            _ => continue,
        };
        out[i] = Some(border(b));
    }
}

fn cell_props(p: Node, cell: &mut Cell, borders: &mut [Edge; 6]) {
    for n in elements(p) {
        match n.tag_name().name() {
            "tcW" => cell.width = (attr(n, "type") != Some("pct") && attr(n, "type") != Some("auto")).then(|| twa(n, "w")).flatten().filter(|w| *w > 0.5),
            "vMerge" => cell.merge = if attr(n, "val") == Some("restart") { Merge::Start } else { Merge::Continue },
            "tcBorders" => edges(n, borders),
            "shd" => cell.shade = shade(n),
            "vAlign" => cell.valign = valign(attr(n, "val")),
            "textDirection" => {
                cell.turned = match attr(n, "val") {
                    Some("btLr" | "tbLrV") => 270.0,
                    Some("tbRl" | "tbRlV") => 90.0,
                    _ => 0.0,
                }
            }
            "tcMar" => {
                for (i, k) in [["top", "top"], ["right", "end"], ["bottom", "bottom"], ["left", "start"]].iter().enumerate() {
                    if let Some(v) = child(n, k[0]).or_else(|| child(n, k[1])).and_then(|m| twa(m, "w")) {
                        cell.margins[i] = Some(v);
                    }
                }
            }
            _ => {}
        }
    }
}

fn valign(v: Option<&str>) -> VAlign {
    match v {
        Some("center" | "both") => VAlign::Center,
        Some("bottom") => VAlign::Bottom,
        _ => VAlign::Top,
    }
}

/// The version of a drawing for recent readers, when it is one we know.
fn choice<'a, 'i>(n: Node<'a, 'i>) -> Option<Node<'a, 'i>> {
    elements(n)
        .find(|c| c.tag_name().name() == "Choice" && attr(*c, "Requires").is_some_and(|r| r.split(' ').all(|r| matches!(r, "wps" | "wpg" | "wp14" | "w14" | "wpi"))))
        .or_else(|| child(n, "Fallback"))
}

const VML: &[&str] = &["shape", "rect", "roundrect", "oval", "line", "group"];

fn css<'a>(n: Node<'a, '_>) -> HashMap<&'a str, &'a str> {
    attr(n, "style").unwrap_or("").split(';').filter_map(|p| p.split_once(':')).map(|(k, v)| (k.trim(), v.trim())).collect()
}

/// A length with its unit; without one, in pixels of the old drawings, which are points here.
fn length(v: &str) -> Option<f32> {
    let i = v.find(|c: char| c.is_alphabetic() || c == '%').unwrap_or(v.len());
    let x: f32 = v[..i].trim().parse().ok()?;
    Some(match &v[i..] {
        "in" => x * 72.0,
        "cm" => x * 28.346,
        "mm" => x * 2.8346,
        "px" => x * 0.75,
        "%" => return None,
        "" if x.abs() > 2000.0 => x / 12700.0,
        _ => x,
    })
}

/// Fields whose value depends on the page.
fn live(code: &str) -> Option<Kind> {
    match code.split_whitespace().next()?.to_ascii_uppercase().as_str() {
        "PAGE" => Some(Kind::PageNumber),
        "NUMPAGES" | "SECTIONPAGES" => Some(Kind::PageCount),
        _ => None,
    }
}

fn target(code: &str) -> Option<Rc<str>> {
    let rest = code.trim().strip_prefix("HYPERLINK")?.trim_start();
    let url = rest.strip_prefix('"')?.split('"').next()?;
    url.contains(':').then(|| Rc::from(url))
}

/// Characters of the symbol fonts, turned into ones that any font may hold.
pub fn symbols(s: &str, f: &mut RunFmt) -> String {
    let font = f.font.to_string();
    let known = matches!(font.as_str(), "Symbol" | "Wingdings" | "Wingdings 2" | "Wingdings 3" | "Webdings");
    let map = |c: char| -> char {
        let code = c as u32;
        let low = if (0xF000..0xF100).contains(&code) { code - 0xF000 } else { code };
        match (font.as_str(), low) {
            ("Wingdings", 0xA7) => '▪',
            ("Wingdings", 0x6E) => '■',
            ("Wingdings", 0x6F | 0xA8) => '□',
            ("Wingdings", 0x71) => '❑',
            ("Wingdings", 0x6C) => '●',
            ("Wingdings", 0x9F) => '•',
            ("Wingdings", 0x76) => '❖',
            ("Wingdings", 0xD8) => '➢',
            ("Wingdings", 0xE0 | 0xF0) => '→',
            ("Wingdings", 0xE8) => '➔',
            ("Wingdings", 0xFC) => '✓',
            ("Wingdings", 0xFB) => '✗',
            ("Wingdings", 0xFE) => '☑',
            ("Wingdings", 0x4A) => '☺',
            ("Wingdings 2", 0x50) => '✓',
            ("Wingdings 2", 0x52) => '☑',
            ("Wingdings 2", 0xA3) => '□',
            ("Symbol", 0xB7) => '•',
            ("Symbol", 0xAE) => '→',
            ("Symbol", 0xAC) => '←',
            ("Symbol", 0xB3) => '≥',
            ("Symbol", 0xA3) => '≤',
            ("Symbol", 0xB9) => '≠',
            ("Symbol", 0xB1) => '±',
            ("Symbol", 0xB4) => '×',
            ("Symbol", 0xB0) => '°',
            ("Symbol", 0xA5) => '∞',
            ("Symbol", 0xD0) => '∠',
            ("Symbol", 0x2D) => '−',
            ("Symbol", 0xAB) => '↔',
            ("Symbol", 0xD6) => '√',
            ("Symbol", 0xDB) => '⇔',
            ("Symbol", 0xDE) => '⇒',
            ("Symbol", 0x40..=0x7A) => {
                const GREEK: &str = "≅ΑΒΧΔΕΦΓΗΙϑΚΛΜΝΟΠΘΡΣΤΥςΩΞΨΖ[∴]⊥_‾αβχδεφγηιϕκλμνοπθρστυϖωξψζ";
                GREEK.chars().nth(low as usize - 0x40).unwrap_or(c)
            }
            _ if (0xF000..0xF100).contains(&code) => char::from_u32(low).filter(|c| !c.is_control()).unwrap_or('•'),
            _ => c,
        }
    };
    let out: String = s.chars().map(map).collect();
    if known {
        // Any font that holds the sign will do.
        f.font = Rc::from("Arial");
        f.bold = false;
        f.italic = false;
    }
    out
}
