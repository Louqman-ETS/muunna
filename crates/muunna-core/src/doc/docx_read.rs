//! Word (.docx) reader: text, styles, lists, tables, pictures, notes, page geometry, headers and footers.

use super::*;
use crate::{Result, invalid};
use roxmltree::Node;
use std::collections::HashMap;
use xml::{Package, attr, child, elements};

#[derive(Clone, Default)]
struct RunProps {
    style: Style,
    hidden: bool,
}

#[derive(Clone, Default)]
struct StyleDef {
    based: Option<String>,
    name: String,
    heading: Option<u8>,
    num: Option<(String, u8)>,
    run: Vec<(String, Option<String>)>,
    para: ParaProps,
    borders: Option<bool>,
    /// Table style parts: name, cell colour, bold, text colour.
    parts: Vec<(String, Option<[u8; 3]>, bool, Option<[u8; 3]>)>,
}

#[derive(Clone, Default)]
struct ParaProps {
    align: Option<Align>,
    before: Option<f32>,
    after: Option<f32>,
    left: Option<f32>,
    first: Option<f32>,
    line: Option<f32>,
}

#[derive(Clone, Copy)]
struct Level {
    ordered: bool,
    start: u64,
    hidden: bool,
}

struct Reader {
    doc: Document,
    styles: HashMap<String, StyleDef>,
    default_para: ParaProps,
    default_style: Option<String>,
    /// `numId` to its nine levels.
    lists: HashMap<String, Vec<Level>>,
    notes: HashMap<String, Vec<Inline>>,
    pkg: Package,
    loaded: HashMap<String, Option<usize>>,
    /// Theme fonts for headings and text.
    theme: (Option<String>, Option<String>),
    depth: usize,
}

type Rels = HashMap<String, (String, bool)>;

fn twips(v: &str) -> Option<f32> {
    v.parse::<f32>().ok().map(|v| v / 20.0)
}

/// `w:b` and friends are on unless they say otherwise.
fn on(v: Option<&str>) -> bool {
    !matches!(v, Some("0" | "false" | "off" | "none"))
}

pub fn read(data: Vec<u8>) -> Result<Document> {
    let mut pkg = Package::open(data)?;
    let root = rels(&mut pkg, "_rels/.rels", "");
    let main = root
        .values()
        .map(|r| r.0.clone())
        .find(|t| t.ends_with("document.xml") || t.ends_with("document2.xml"))
        .unwrap_or_else(|| "word/document.xml".into());
    let body = pkg.text(&main).ok_or_else(|| invalid("not a Word document"))?;
    let rel_path = match main.rsplit_once('/') {
        Some((d, f)) => format!("{d}/_rels/{f}.rels"),
        None => format!("_rels/{main}.rels"),
    };
    let doc_rels = rels(&mut pkg, &rel_path, &main);
    let dir = main.rsplit_once('/').map_or("", |d| d.0).to_string();

    let mut r = Reader {
        doc: Document::default(),
        styles: HashMap::new(),
        default_para: ParaProps::default(),
        default_style: None,
        lists: HashMap::new(),
        notes: HashMap::new(),
        pkg,
        loaded: HashMap::new(),
        theme: (None, None),
        depth: 0,
    };
    if let Some(s) = r.pkg.text(&format!("{dir}/theme/theme1.xml"))
        && let Ok(t) = xml::parse(&s)
    {
        let font = |kind: &str| {
            let f = t.descendants().find(|n| n.tag_name().name() == kind)?;
            child(f, "latin").and_then(|l| attr(l, "typeface")).filter(|f| !f.is_empty()).map(str::to_string)
        };
        r.theme = (font("majorFont"), font("minorFont"));
    }
    if let Some(s) = r.pkg.text(&format!("{dir}/styles.xml")) {
        r.read_styles(&s)?;
    }
    if let Some(s) = r.pkg.text(&format!("{dir}/numbering.xml")) {
        r.read_numbering(&s)?;
    }
    for file in ["footnotes", "endnotes"] {
        if let Some(s) = r.pkg.text(&format!("{dir}/{file}.xml")) {
            let path = format!("{dir}/{file}.xml");
            let note_rels = rels(&mut r.pkg, &format!("{dir}/_rels/{file}.xml.rels"), &path);
            let tree = xml::parse(&s)?;
            for n in elements(tree.root_element()) {
                let (Some(id), None) = (attr(n, "id"), attr(n, "type")) else { continue };
                let mut inl = Vec::new();
                for b in r.blocks(n, &note_rels) {
                    if let Block::Para { inlines, .. } = b {
                        if !inl.is_empty() {
                            inl.push(Inline::Break);
                        }
                        inl.extend(inlines);
                    }
                }
                r.notes.insert(format!("{file}{id}"), inl);
            }
        }
    }
    if let Some(s) = r.pkg.text("docProps/core.xml")
        && let Ok(t) = xml::parse(&s)
    {
        for n in elements(t.root_element()) {
            let v = n.text().map(|s| s.trim().to_string()).filter(|s| !s.is_empty());
            match n.tag_name().name() {
                "title" => r.doc.meta.title = v,
                "creator" => r.doc.meta.author = v,
                "language" => r.doc.meta.lang = v,
                _ => {}
            }
        }
    }

    let tree = xml::parse(&body)?;
    let b = child(tree.root_element(), "body").ok_or_else(|| invalid("empty Word document"))?;
    let blocks = r.blocks(b, &doc_rels);
    r.doc.blocks = blocks;

    // The last section describes the page; sections inside the text are rare enough to follow it.
    if let Some(sect) = b.descendants().filter(|n| n.tag_name().name() == "sectPr").last() {
        r.section(sect, &doc_rels);
    }
    Ok(r.doc)
}

fn rels(pkg: &mut Package, path: &str, base: &str) -> Rels {
    let mut out = HashMap::new();
    let Some(s) = pkg.text(path) else { return out };
    let Ok(t) = xml::parse(&s) else { return out };
    for n in elements(t.root_element()) {
        if let (Some(id), Some(target)) = (attr(n, "Id"), attr(n, "Target")) {
            let external = attr(n, "TargetMode") == Some("External");
            let target = if external { target.to_string() } else { xml::resolve(base, target) };
            out.insert(id.to_string(), (target, external));
        }
    }
    out
}

fn para_props(ppr: Node) -> ParaProps {
    let mut p = ParaProps::default();
    for n in elements(ppr) {
        match n.tag_name().name() {
            "jc" => {
                p.align = attr(n, "val").map(|v| match v {
                    "center" => Align::Center,
                    "right" | "end" => Align::Right,
                    "both" | "distribute" => Align::Justify,
                    _ => Align::Left,
                })
            }
            "spacing" => {
                p.before = attr(n, "before").and_then(twips);
                p.after = attr(n, "after").and_then(twips);
                if attr(n, "lineRule").is_none_or(|r| r == "auto") {
                    p.line = attr(n, "line").and_then(|v| v.parse::<f32>().ok()).map(|v| v / 240.0);
                }
            }
            "ind" => {
                p.left = attr(n, "left").or_else(|| attr(n, "start")).and_then(twips);
                p.first = attr(n, "firstLine")
                    .and_then(twips)
                    .or_else(|| attr(n, "hanging").and_then(twips).map(|v| -v));
            }
            _ => {}
        }
    }
    p
}

impl ParaProps {
    fn or(self, o: &ParaProps) -> ParaProps {
        ParaProps {
            align: self.align.or(o.align),
            before: self.before.or(o.before),
            after: self.after.or(o.after),
            left: self.left.or(o.left),
            first: self.first.or(o.first),
            line: self.line.or(o.line),
        }
    }
}

/// Run properties are kept as name/value pairs so that styles can be layered cheaply.
fn run_pairs(rpr: Node, theme: &(Option<String>, Option<String>)) -> Vec<(String, Option<String>)> {
    elements(rpr)
        .filter_map(|n| {
            let name = n.tag_name().name();
            let val = match name {
                "rFonts" => match attr(n, "asciiTheme").or_else(|| attr(n, "hAnsiTheme")) {
                    Some(t) if t.starts_with("major") => theme.0.as_deref(),
                    Some(_) => theme.1.as_deref(),
                    None => attr(n, "ascii").or_else(|| attr(n, "hAnsi")).or_else(|| attr(n, "cs")),
                },
                "shd" => attr(n, "fill"),
                _ => attr(n, "val"),
            };
            let known = matches!(
                name,
                "b" | "i" | "u" | "strike" | "dstrike" | "vertAlign" | "color" | "highlight" | "shd" | "sz" | "rFonts" | "vanish"
            );
            known.then(|| (name.to_string(), val.map(str::to_string)))
        })
        .collect()
}

fn apply(p: &mut RunProps, pairs: &[(String, Option<String>)]) {
    for (k, v) in pairs {
        let v = v.as_deref();
        match k.as_str() {
            "b" => p.style.bold = on(v),
            "i" => p.style.italic = on(v),
            "u" => p.style.underline = on(v),
            "strike" | "dstrike" => p.style.strike = on(v),
            "vanish" => p.hidden = on(v),
            "vertAlign" => {
                p.style.sup = v == Some("superscript");
                p.style.sub = v == Some("subscript");
            }
            "color" => p.style.color = v.filter(|v| *v != "auto").and_then(parse_color),
            "highlight" => p.style.highlight = v.and_then(named_highlight),
            "shd" => p.style.highlight = v.filter(|v| *v != "auto").and_then(parse_color).filter(|c| *c != [255; 3]),
            "sz" => p.style.size = v.and_then(|v| v.parse::<f32>().ok()).map(|v| v / 2.0),
            "rFonts" => {
                if let Some(v) = v {
                    p.style.font = Some(Arc::from(v));
                }
            }
            _ => {}
        }
    }
}

pub(crate) fn named_highlight(v: &str) -> Option<[u8; 3]> {
    Some(match v {
        "yellow" => [255, 255, 0],
        "green" => [0, 255, 0],
        "cyan" => [0, 255, 255],
        "magenta" => [255, 0, 255],
        "blue" => [0, 0, 255],
        "red" => [255, 0, 0],
        "darkBlue" => [0, 0, 139],
        "darkCyan" => [0, 139, 139],
        "darkGreen" => [0, 100, 0],
        "darkMagenta" => [139, 0, 139],
        "darkRed" => [139, 0, 0],
        "darkYellow" => [128, 128, 0],
        "darkGray" => [169, 169, 169],
        "lightGray" => [211, 211, 211],
        "black" => [0, 0, 0],
        _ => return None,
    })
}

const MONO: [&str; 8] =
    ["Consolas", "Courier New", "Courier", "Menlo", "Monaco", "SF Mono", "Cascadia Code", "Liberation Mono"];

impl Reader {
    fn read_styles(&mut self, s: &str) -> Result<()> {
        let t = xml::parse(s)?;
        for n in elements(t.root_element()) {
            match n.tag_name().name() {
                "docDefaults" => {
                    if let Some(rpr) = n.descendants().find(|n| n.tag_name().name() == "rPr") {
                        let mut p = RunProps::default();
                        apply(&mut p, &run_pairs(rpr, &self.theme));
                        self.doc.meta.size = p.style.size;
                        self.doc.meta.font = p.style.font.map(|f| f.to_string());
                        if let Some(l) = child(rpr, "lang") {
                            self.doc.meta.lang = attr(l, "val").map(str::to_string);
                        }
                    }
                    if let Some(ppr) = n.descendants().find(|n| n.tag_name().name() == "pPr") {
                        self.default_para = para_props(ppr);
                    }
                }
                "style" => {
                    let Some(id) = attr(n, "styleId") else { continue };
                    let mut d = StyleDef {
                        based: child(n, "basedOn").and_then(|b| attr(b, "val")).map(str::to_string),
                        name: child(n, "name").and_then(|b| attr(b, "val")).unwrap_or("").to_lowercase(),
                        ..Default::default()
                    };
                    if let Some(l) = d.name.strip_prefix("heading ").and_then(|l| l.trim().parse::<u8>().ok()) {
                        d.heading = Some(l.clamp(1, 6));
                    }
                    if let Some(ppr) = child(n, "pPr") {
                        d.para = para_props(ppr);
                        if let Some(o) = child(ppr, "outlineLvl").and_then(|o| attr(o, "val")?.parse::<u8>().ok())
                            && o < 6
                        {
                            d.heading = d.heading.or(Some(o + 1));
                        }
                        d.num = num_pr(ppr);
                    }
                    if let Some(rpr) = child(n, "rPr") {
                        d.run = run_pairs(rpr, &self.theme);
                    }
                    if attr(n, "type") == Some("table") {
                        d.borders = n
                            .descendants()
                            .find(|n| n.tag_name().name() == "tblBorders")
                            .map(|b| elements(b).any(|e| on(attr(e, "val")) && attr(e, "val") != Some("nil")));
                        for part in elements(n).filter(|n| n.tag_name().name() == "tblStylePr") {
                            let find = |tag: &str| part.descendants().find(|n| n.tag_name().name() == tag);
                            d.parts.push((
                                attr(part, "type").unwrap_or("").to_string(),
                                find("shd").and_then(|s| attr(s, "fill")).and_then(parse_color),
                                find("b").is_some_and(|b| on(attr(b, "val"))),
                                find("color").and_then(|c| attr(c, "val")).and_then(parse_color),
                            ));
                        }
                    }
                    if attr(n, "type") == Some("paragraph") && attr(n, "default").is_some_and(|d| on(Some(d))) {
                        self.default_style = Some(id.to_string());
                    }
                    self.styles.insert(id.to_string(), d);
                }
                _ => {}
            }
        }
        // "Normal" often holds the real defaults.
        if let Some(id) = self.default_style.clone() {
            let mut p = RunProps::default();
            self.style_run(&id, &mut p);
            self.doc.meta.size = p.style.size.or(self.doc.meta.size);
            self.doc.meta.font = p.style.font.map(|f| f.to_string()).or(self.doc.meta.font.take());
        }
        Ok(())
    }

    fn read_numbering(&mut self, s: &str) -> Result<()> {
        let t = xml::parse(s)?;
        let mut abstracts: HashMap<&str, Vec<Level>> = HashMap::new();
        for a in elements(t.root_element()).filter(|n| n.tag_name().name() == "abstractNum") {
            let mut levels = vec![Level { ordered: false, start: 1, hidden: false }; 9];
            for l in elements(a).filter(|n| n.tag_name().name() == "lvl") {
                let Some(i) = attr(l, "ilvl").and_then(|v| v.parse::<usize>().ok()).filter(|i| *i < 9) else { continue };
                let fmt = child(l, "numFmt").and_then(|f| attr(f, "val")).unwrap_or("decimal");
                levels[i] = Level {
                    ordered: fmt != "bullet" && fmt != "none",
                    hidden: fmt == "none",
                    start: child(l, "start").and_then(|s| attr(s, "val")?.parse().ok()).unwrap_or(1),
                };
            }
            abstracts.insert(attr(a, "abstractNumId").unwrap_or(""), levels);
        }
        for n in elements(t.root_element()).filter(|n| n.tag_name().name() == "num") {
            let (Some(id), Some(a)) = (attr(n, "numId"), child(n, "abstractNumId").and_then(|a| attr(a, "val"))) else {
                continue;
            };
            let Some(mut levels) = abstracts.get(a).cloned() else { continue };
            for o in elements(n).filter(|n| n.tag_name().name() == "lvlOverride") {
                if let (Some(i), Some(s)) = (
                    attr(o, "ilvl").and_then(|v| v.parse::<usize>().ok()).filter(|i| *i < 9),
                    child(o, "startOverride").and_then(|s| attr(s, "val")?.parse().ok()),
                ) {
                    levels[i].start = s;
                }
            }
            self.lists.insert(id.to_string(), levels);
        }
        Ok(())
    }

    /// The style and its ancestors, oldest first.
    fn chain(&self, id: &str) -> Vec<&StyleDef> {
        let mut out = Vec::new();
        let mut cur = Some(id.to_string());
        while let Some(d) = cur.and_then(|c| self.styles.get(&c)) {
            out.push(d);
            if out.len() > 20 {
                break;
            }
            cur = d.based.clone();
        }
        out.reverse();
        out
    }

    fn style_run(&self, id: &str, p: &mut RunProps) {
        for d in self.chain(id) {
            apply(p, &d.run);
            if d.name.contains("code") || d.name.contains("verbatim") {
                p.style.code = true;
            }
        }
    }

    fn section(&mut self, sect: Node, rels: &Rels) {
        let mut page = Page::default();
        if let Some(s) = child(sect, "pgSz") {
            page.width = attr(s, "w").and_then(twips).filter(|v| *v > 72.0).unwrap_or(page.width);
            page.height = attr(s, "h").and_then(twips).filter(|v| *v > 72.0).unwrap_or(page.height);
        }
        if let Some(m) = child(sect, "pgMar") {
            let g = |n: &str, d: f32| attr(m, n).and_then(twips).map_or(d, |v| v.abs().min(300.0));
            page = Page { top: g("top", 72.0), right: g("right", 72.0), bottom: g("bottom", 72.0), left: g("left", 72.0), ..page };
        }
        self.doc.meta.page = Some(page);
        for (kind, footer) in [("headerReference", false), ("footerReference", true)] {
            let Some(id) = elements(sect)
                .filter(|n| n.tag_name().name() == kind)
                .find(|n| attr(*n, "type").is_none_or(|t| t == "default"))
                .and_then(|n| attr(n, "id"))
            else {
                continue;
            };
            let Some((path, false)) = rels.get(id).cloned() else { continue };
            let Some(s) = self.pkg.text(&path) else { continue };
            let Ok(t) = xml::parse(&s) else { continue };
            let sub = path.rsplit_once('/').map(|(d, f)| format!("{d}/_rels/{f}.rels")).unwrap_or_default();
            let part_rels = self::rels(&mut self.pkg, &sub, &path);
            let mut b = self.blocks(t.root_element(), &part_rels);
            b.retain(|b| !matches!(b, Block::Para { inlines, .. } if inlines.is_empty()));
            if footer { self.doc.meta.footer = b } else { self.doc.meta.header = b }
        }
    }

    fn blocks(&mut self, parent: Node, rels: &Rels) -> Vec<Block> {
        if self.depth > 60 {
            return Vec::new();
        }
        self.depth += 1;
        let mut out = Vec::new();
        let mut lists = Lists::default();
        self.collect(parent, rels, &mut out, &mut lists);
        lists.close(0, &mut out);
        self.depth -= 1;
        out
    }

    fn collect(&mut self, parent: Node, rels: &Rels, out: &mut Vec<Block>, lists: &mut Lists) {
        for n in elements(parent) {
            match n.tag_name().name() {
                "p" => self.paragraph(n, rels, out, lists),
                "tbl" => {
                    lists.close(0, out);
                    let t = self.table(n, rels);
                    if !t.rows.is_empty() {
                        out.push(Block::Table(t));
                    }
                }
                "sdt" => {
                    if let Some(c) = child(n, "sdtContent") {
                        self.collect(c, rels, out, lists);
                    }
                }
                "ins" | "customXml" | "smartTag" => self.collect(n, rels, out, lists),
                _ => {}
            }
        }
    }

    fn paragraph(&mut self, p: Node, rels: &Rels, out: &mut Vec<Block>, lists: &mut Lists) {
        let ppr = child(p, "pPr");
        let style_id = ppr
            .and_then(|n| child(n, "pStyle"))
            .and_then(|s| attr(s, "val"))
            .map(str::to_string)
            .or_else(|| self.default_style.clone())
            .unwrap_or_default();
        let mut base = RunProps::default();
        self.style_run(&style_id, &mut base);
        let (mut heading, mut num, mut code, mut quote) = (None, None, false, false);
        let mut props = ppr.map(para_props).unwrap_or_default();
        let mut inherited = ParaProps::default();
        for d in self.chain(&style_id) {
            heading = d.heading.or(heading);
            num = d.num.clone().or(num);
            code |= matches!(d.name.as_str(), "source code" | "html preformatted" | "code" | "code block" | "macro text");
            quote |= matches!(d.name.as_str(), "quote" | "intense quote" | "block text" | "block quote");
            inherited = d.para.clone().or(&inherited);
        }
        let title = self.styles.get(&style_id).is_some_and(|d| d.name == "title");
        if title {
            heading = Some(1);
        }
        if let Some(l) = ppr.and_then(|n| child(n, "outlineLvl")).and_then(|o| attr(o, "val")?.parse::<u8>().ok())
            && l < 6
        {
            heading = Some(l + 1);
        }
        if let Some(n) = ppr.and_then(num_pr) {
            num = Some(n);
        }
        props = props.or(&inherited).or(&self.default_para);

        // The defaults apply to the whole document, so runs only record what differs.
        if base.style.size == self.doc.meta.size {
            base.style.size = None;
        }
        if base.style.font.as_deref() == self.doc.meta.font.as_deref() {
            base.style.font = None;
        }

        let mut run = Runs { out: Vec::new(), field: Vec::new(), breaks: false };
        if ppr.and_then(|n| child(n, "pageBreakBefore")).is_some_and(|n| on(attr(n, "val"))) && !out.is_empty() {
            lists.close(0, out);
            out.push(Block::PageBreak);
        }
        self.runs(p, rels, &base, &None, &mut run);
        let mut inlines = run.out;
        let page_break = run.breaks;

        let fmt = ParaFmt {
            align: props.align.unwrap_or_default(),
            before: props.before,
            after: props.after,
            indent: props.left.unwrap_or(0.0),
            first: props.first.unwrap_or(0.0),
            line: props.line,
        };
        if code {
            let text = plain(&inlines);
            lists.close(0, out);
            if let Some(Block::Code { text: t, .. }) = out.last_mut() {
                t.push('\n');
                t.push_str(&text);
            } else {
                out.push(Block::Code { lang: None, text });
            }
        } else if let Some(level) = heading.filter(|_| !plain(&inlines).trim().is_empty()) {
            lists.close(0, out);
            out.push(Block::Heading { level, inlines, fmt });
        } else if let Some((id, lvl, info)) = num.as_ref().and_then(|(id, lvl)| {
            let info = *self.lists.get(id)?.get(*lvl as usize)?;
            (!info.hidden).then(|| (id.clone(), *lvl, info))
        }) {
            if !inlines.is_empty() {
                // List geometry is rebuilt from the nesting level.
                let fmt = ParaFmt { indent: 0.0, first: 0.0, ..fmt };
                lists.item(lvl as usize, &id, info, Block::Para { inlines, fmt }, out);
            }
        } else if inlines.is_empty() {
            if !page_break && lists.stack.is_empty() && ppr.and_then(|n| child(n, "pBdr")).is_some() {
                out.push(Block::Rule);
            } else if !page_break && lists.stack.is_empty() {
                // Empty lines are how many documents space their text.
                out.push(Block::Para { inlines, fmt });
            }
        } else {
            let only_picture = inlines.len() == 1 && matches!(inlines[0], Inline::Image(_));
            let continues = props.left.unwrap_or(0.0) > 10.0 && !lists.stack.is_empty() && props.first.unwrap_or(0.0) == 0.0;
            let block = if only_picture && fmt.align == Align::Auto {
                match inlines.remove(0) {
                    Inline::Image(r) => Block::Image(r),
                    other => Block::para(vec![other]),
                }
            } else {
                Block::Para { inlines, fmt }
            };
            if continues {
                lists.append(block);
            } else {
                lists.close(0, out);
                if quote {
                    match out.last_mut() {
                        Some(Block::Quote(q)) => q.push(block),
                        _ => out.push(Block::Quote(vec![block])),
                    }
                } else {
                    out.push(block);
                }
            }
        }
        if page_break {
            lists.close(0, out);
            out.push(Block::PageBreak);
        }
    }

    fn runs(&mut self, parent: Node, rels: &Rels, base: &RunProps, link: &Option<Arc<str>>, run: &mut Runs) {
        for n in elements(parent) {
            match n.tag_name().name() {
                "r" => self.run(n, rels, base, link, run),
                "hyperlink" => {
                    let target = attr(n, "id")
                        .and_then(|id| rels.get(id))
                        .filter(|r| r.1)
                        .map(|r| Arc::from(r.0.as_str()));
                    self.runs(n, rels, base, &target.or_else(|| link.clone()), run);
                }
                "fldSimple" => match field_kind(attr(n, "instr").unwrap_or("")) {
                    Some(i) => run.out.push(i),
                    None => self.runs(n, rels, base, link, run),
                },
                "ins" | "smartTag" | "customXml" | "dir" | "bdo" | "moveTo" => self.runs(n, rels, base, link, run),
                "sdt" => {
                    if let Some(c) = child(n, "sdtContent") {
                        self.runs(c, rels, base, link, run);
                    }
                }
                "oMath" | "oMathPara" => {
                    self.doc.lost.flatten(n);
                    let s: String = n
                        .descendants()
                        .filter(|n| n.tag_name().name() == "t")
                        .filter_map(|n| n.text())
                        .collect();
                    let style = Style { italic: true, ..base.style.clone() };
                    push_text(&mut run.out, &s, &style, link);
                }
                _ => {}
            }
        }
    }

    fn run(&mut self, r: Node, rels: &Rels, base: &RunProps, link: &Option<Arc<str>>, run: &mut Runs) {
        let mut p = base.clone();
        if let Some(rpr) = child(r, "rPr") {
            if let Some(id) = child(rpr, "rStyle").and_then(|s| attr(s, "val")) {
                self.style_run(id, &mut p);
            }
            apply(&mut p, &run_pairs(rpr, &self.theme));
        }
        if p.hidden {
            return;
        }
        if p.style.font.as_deref().is_some_and(|f| MONO.contains(&f)) {
            p.style.code = true;
            p.style.font = None;
        }
        if p.style.size == self.doc.meta.size {
            p.style.size = None;
        }
        if p.style.font.as_deref() == self.doc.meta.font.as_deref() {
            p.style.font = None;
        }
        if link.is_some() {
            // Links get their look from the target format.
            p.style.underline = false;
            p.style.color = None;
        }
        for n in elements(r) {
            match n.tag_name().name() {
                "fldChar" => match attr(n, "fldCharType") {
                    Some("begin") => run.field.push((String::new(), false, false)),
                    Some("separate") => {
                        if let Some(f) = run.field.last_mut() {
                            f.1 = true;
                            if let Some(i) = field_kind(&f.0) {
                                f.2 = true;
                                run.out.push(i);
                            }
                        }
                    }
                    Some("end") => {
                        if let Some((instr, sep, _)) = run.field.pop()
                            && !sep
                            && let Some(i) = field_kind(&instr)
                        {
                            run.out.push(i);
                        }
                    }
                    _ => {}
                },
                "instrText" => {
                    if let (Some(f), Some(t)) = (run.field.last_mut(), n.text()) {
                        f.0.push_str(t);
                    }
                }
                // The cached result of a page number is replaced by the real one.
                _ if run.field.iter().any(|f| f.2 || !f.1) => {}
                "t" => {
                    let link = link.clone().or_else(|| {
                        run.field.iter().rev().find_map(|f| {
                            let url = f.0.trim().strip_prefix("HYPERLINK")?.trim().trim_matches('"');
                            (!url.starts_with('\\')).then(|| Arc::from(url.split('"').next().unwrap_or(url)))
                        })
                    });
                    push_text(&mut run.out, n.text().unwrap_or(""), &p.style, &link);
                }
                "tab" => push_text(&mut run.out, "\u{2003}", &p.style, link),
                "noBreakHyphen" => push_text(&mut run.out, "\u{2011}", &p.style, link),
                "sym" => {
                    // Symbol fonts have no Unicode text; the usual ones are bullets and check marks.
                    let s = match attr(n, "char").and_then(|c| u32::from_str_radix(c, 16).ok()).map(|c| c & 0xff) {
                        Some(0xfc) => "✓",
                        Some(0xe0) => "→",
                        Some(0x6f | 0xa8) => "☐",
                        Some(0xfe) => "☑",
                        _ => "•",
                    };
                    push_text(&mut run.out, s, &p.style, link);
                }
                "br" => match attr(n, "type") {
                    Some("page") => run.breaks = true,
                    Some("column") => {}
                    _ => run.out.push(Inline::Break),
                },
                "cr" => run.out.push(Inline::Break),
                "footnoteReference" | "endnoteReference" => {
                    let file = if n.tag_name().name().starts_with("foot") { "footnotes" } else { "endnotes" };
                    if let Some(note) = attr(n, "id").and_then(|id| self.notes.get(&format!("{file}{id}"))) {
                        run.out.push(Inline::Note(note.clone()));
                    }
                }
                "drawing" | "pict" | "object" => self.drawing(n, rels, run),
                "AlternateContent" => {
                    let pick = child(n, "Choice").or_else(|| child(n, "Fallback"));
                    if let Some(c) = pick {
                        for d in elements(c) {
                            self.drawing(d, rels, run);
                        }
                    }
                }
                _ => {}
            }
        }
    }

    fn drawing(&mut self, n: Node, rels: &Rels, run: &mut Runs) {
        self.doc.lost.skip(n);
        let extent = n.descendants().find(|n| n.tag_name().name() == "extent");
        let emu = |a: &str| extent.and_then(|e| attr(e, a)?.parse::<f32>().ok()).map(|v| v / 12700.0);
        let alt = n
            .descendants()
            .find(|n| n.tag_name().name() == "docPr")
            .and_then(|d| attr(d, "descr"))
            .unwrap_or("")
            .to_string();
        let ids: Vec<String> = n
            .descendants()
            .filter_map(|n| match n.tag_name().name() {
                "blip" => attr(n, "embed"),
                "imagedata" => attr(n, "id"),
                _ => None,
            })
            .map(str::to_string)
            .collect();
        for id in ids {
            let Some((path, false)) = rels.get(&id).cloned() else { continue };
            let known = self.loaded.get(&path).copied();
            let id = known.unwrap_or_else(|| {
                let id = self.pkg.bytes(&path).and_then(|d| self.doc.add_image(d));
                self.loaded.insert(path, id);
                id
            });
            if let Some(id) = id {
                run.out.push(Inline::Image(ImageRef { id, width: emu("cx"), height: emu("cy"), alt: alt.clone() }));
            }
        }
        // Text boxes.
        for t in n.descendants().filter(|n| n.tag_name().name() == "txbxContent") {
            for b in self.blocks(t, rels) {
                if let Block::Para { inlines, .. } | Block::Heading { inlines, .. } = b
                    && !inlines.is_empty()
                {
                    if !run.out.is_empty() {
                        run.out.push(Inline::Break);
                    }
                    run.out.extend(inlines);
                }
            }
        }
    }

    fn table(&mut self, n: Node, rels: &Rels) -> Table {
        let mut t = Table::default();
        if let Some(g) = child(n, "tblGrid") {
            t.widths = elements(g).filter_map(|c| attr(c, "w").and_then(twips)).collect();
        }
        let pr = child(n, "tblPr");
        let own = pr.and_then(|p| child(p, "tblBorders")).map(|b| {
            elements(b).any(|e| !matches!(attr(e, "val"), Some("none" | "nil")))
        });
        let styled = pr
            .and_then(|p| child(p, "tblStyle"))
            .and_then(|s| attr(s, "val"))
            .and_then(|id| self.chain(id).iter().rev().find_map(|d| d.borders));
        let cell_borders = n.descendants().any(|n| n.tag_name().name() == "tcBorders");
        t.borderless = !own.or(styled).unwrap_or(false) && !cell_borders;

        // Vertical merges are stated cell by cell; `open` maps a column to the cell to extend.
        let mut open: HashMap<usize, (usize, usize)> = HashMap::new();
        let rows: Vec<Node> = elements(n)
            .flat_map(|r| match r.tag_name().name() {
                "sdt" => child(r, "sdtContent").map(|c| elements(c).collect::<Vec<_>>()).unwrap_or_default(),
                _ => vec![r],
            })
            .filter(|r| r.tag_name().name() == "tr")
            .collect();
        for tr in rows {
            let mut row: Vec<Cell> = Vec::new();
            let mut col = 0;
            let y = t.rows.len();
            if y == 0 {
                t.header = child(tr, "trPr").and_then(|p| child(p, "tblHeader")).is_some_and(|h| on(attr(h, "val")));
            }
            for tc in elements(tr).filter(|c| c.tag_name().name() == "tc") {
                let pr = child(tc, "tcPr");
                let span = pr
                    .and_then(|p| child(p, "gridSpan"))
                    .and_then(|g| attr(g, "val")?.parse::<u16>().ok())
                    .unwrap_or(1)
                    .clamp(1, 200);
                let merge = pr.and_then(|p| child(p, "vMerge"));
                if merge.is_some_and(|m| attr(m, "val") != Some("restart"))
                    && let Some(&(ry, rx)) = open.get(&col)
                {
                    t.rows[ry][rx].rowspan += 1;
                    col += span as usize;
                    continue;
                }
                let mut blocks = self.blocks(tc, rels);
                while blocks.len() > 1 && matches!(blocks.last(), Some(Block::Para { inlines, .. }) if inlines.is_empty()) {
                    blocks.pop();
                }
                let fill = pr
                    .and_then(|p| child(p, "shd"))
                    .and_then(|s| attr(s, "fill"))
                    .filter(|f| *f != "auto")
                    .and_then(parse_color)
                    .filter(|c| *c != [255; 3]);
                if merge.is_some() {
                    open.insert(col, (y, row.len()));
                } else {
                    open.remove(&col);
                }
                row.push(Cell { blocks, colspan: span, rowspan: 1, fill, align: Align::Auto });
                col += span as usize;
            }
            t.rows.push(row);
        }
        if t.columns() != t.widths.len() {
            t.widths.clear();
        }
        if let Some(id) = pr.and_then(|p| child(p, "tblStyle")).and_then(|s| attr(s, "val")) {
            let parts: Vec<_> = self.chain(id).iter().flat_map(|d| d.parts.clone()).collect();
            let look = pr.and_then(|p| child(p, "tblLook"));
            // Older files hold the same switches in one hexadecimal number.
            let bits = look.and_then(|l| attr(l, "val")).and_then(|v| u32::from_str_radix(v, 16).ok()).unwrap_or(0x04a0);
            let flag = |name: &str, bit: u32| look.and_then(|l| attr(l, name)).map_or(bits & bit != 0, |v| on(Some(v)));
            dress(&mut t, &parts, flag("firstRow", 0x20), flag("firstColumn", 0x80), !flag("noHBand", 0x200));
        }
        t
    }
}

type Part = (String, Option<[u8; 3]>, bool, Option<[u8; 3]>);

/// Applies the parts of a table style: header row, first column and bands.
fn dress(t: &mut Table, parts: &[Part], first_row: bool, first_col: bool, bands: bool) {
    let part = |name: &str| parts.iter().rev().find(|p| p.0 == name);
    for (y, row) in t.rows.iter_mut().enumerate() {
        for (x, cell) in row.iter_mut().enumerate() {
            let band = if (y + usize::from(!first_row)) % 2 == 1 { "band1Horz" } else { "band2Horz" };
            let mut names = Vec::new();
            if bands && !(first_row && y == 0) {
                names.push(band);
            }
            if first_col && x == 0 {
                names.push("firstCol");
            }
            if first_row && y == 0 {
                names.push("firstRow");
            }
            let own = cell.fill;
            for p in names.into_iter().filter_map(part) {
                cell.fill = own.or(p.1).or(cell.fill);
                for b in &mut cell.blocks {
                    let (Block::Para { inlines, .. } | Block::Heading { inlines, .. }) = b else { continue };
                    for i in inlines {
                        if let Inline::Text { style, .. } = i {
                            style.bold |= p.2;
                            style.color = style.color.or(p.3);
                        }
                    }
                }
            }
        }
    }
}

struct Runs {
    out: Vec<Inline>,
    /// Open fields: instruction, past the separator, result replaced.
    field: Vec<(String, bool, bool)>,
    breaks: bool,
}

fn field_kind(instr: &str) -> Option<Inline> {
    match instr.split_whitespace().next()? {
        "PAGE" => Some(Inline::PageNumber),
        "NUMPAGES" | "SECTIONPAGES" => Some(Inline::PageCount),
        _ => None,
    }
}

fn num_pr(ppr: Node) -> Option<(String, u8)> {
    let n = child(ppr, "numPr")?;
    let id = child(n, "numId").and_then(|i| attr(i, "val"))?.to_string();
    let lvl = child(n, "ilvl").and_then(|i| attr(i, "val")?.parse().ok()).unwrap_or(0);
    Some((id, lvl))
}

/// Rebuilds nested lists from Word's flat "paragraph at level N" representation.
#[derive(Default)]
struct Lists {
    stack: Vec<OpenList>,
    /// Next number of each list, so that a list interrupted by text goes on counting.
    counters: HashMap<(String, usize), u64>,
}

struct OpenList {
    id: String,
    level: usize,
    start: Option<u64>,
    items: Vec<Vec<Block>>,
}

impl Lists {
    fn item(&mut self, level: usize, id: &str, info: Level, block: Block, out: &mut Vec<Block>) {
        while self.stack.last().is_some_and(|l| l.level > level || (l.level == level && (l.id != id || l.start.is_some() != info.ordered))) {
            self.close_one(out);
        }
        if self.stack.last().is_none_or(|l| l.level < level) {
            // Deeper levels restart each time their parent moves on.
            self.counters.retain(|(i, l), _| i != id || *l <= level);
            let next = *self.counters.get(&(id.to_string(), level)).unwrap_or(&info.start);
            self.stack.push(OpenList { id: id.into(), level, start: info.ordered.then_some(next), items: Vec::new() });
        }
        *self.counters.entry((id.to_string(), level)).or_insert(info.start) += 1;
        self.counters.retain(|(i, l), _| i != id || *l <= level);
        self.stack.last_mut().unwrap().items.push(vec![block]);
    }

    fn append(&mut self, block: Block) {
        if let Some(i) = self.stack.last_mut().and_then(|l| l.items.last_mut()) {
            i.push(block);
        }
    }

    fn close_one(&mut self, out: &mut Vec<Block>) {
        let Some(l) = self.stack.pop() else { return };
        let b = Block::List { start: l.start, items: l.items };
        match self.stack.last_mut().and_then(|p| p.items.last_mut()) {
            Some(parent) => parent.push(b),
            None => out.push(b),
        }
    }

    fn close(&mut self, keep: usize, out: &mut Vec<Block>) {
        while self.stack.len() > keep {
            self.close_one(out);
        }
    }
}
