//! The Word file.

use super::blocks::{Align, Block, Float, Kind, Layout, Look, Page, Para, Piece, Pitch, What, spacer};
use super::scan::Book;
use super::tables::{Border, Grid};
use crate::Result;
use crate::doc::epub;
use crate::doc::xml::{PackageWriter, escape};
use std::collections::HashMap;
use std::fmt::Write;
use std::sync::Arc;

const NS: &str = "xmlns:w=\"http://schemas.openxmlformats.org/wordprocessingml/2006/main\" xmlns:r=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships\" xmlns:wp=\"http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing\" xmlns:a=\"http://schemas.openxmlformats.org/drawingml/2006/main\" xmlns:pic=\"http://schemas.openxmlformats.org/drawingml/2006/picture\" xmlns:mc=\"http://schemas.openxmlformats.org/markup-compatibility/2006\" xmlns:wps=\"http://schemas.microsoft.com/office/word/2010/wordprocessingShape\"";
const REL: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
const XML: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n";

fn tw(v: f64) -> i64 {
    (v * 20.0).round() as i64
}

/// An address that Word accepts, or nothing: a bad one makes it refuse the whole file.
fn address(s: &str) -> Option<String> {
    let s = s.trim();
    let low = s.to_lowercase();
    let known = ["http://", "https://", "mailto:", "ftp://", "tel:"].iter().find(|p| low.starts_with(**p))?;
    if s.len() <= known.len() {
        return None;
    }
    let mut out = String::new();
    let mut anchor = false;
    for c in s.chars() {
        match c {
            '#' if anchor => out.push_str("%23"),
            '#' => {
                anchor = true;
                out.push(c);
            }
            c if c <= ' ' || "\"<>\\^`{|}[]".contains(c) => {
                let _ = write!(out, "%{:02X}", c as u32);
            }
            c => out.push(c),
        }
    }
    Some(out)
}

fn emu(v: f64) -> i64 {
    (v * 12700.0).round() as i64
}

fn hex(c: [u8; 3]) -> String {
    format!("{:02X}{:02X}{:02X}", c[0], c[1], c[2])
}

/// A list: how its marks look and count.
struct List {
    bullet: bool,
    kind: &'static str,
    text: String,
    look: Look,
    start: u64,
    /// The number of the last item, and its place.
    last: u64,
    at: i64,
}

struct Writer<'a> {
    book: &'a Book,
    page: &'a Page,
    links: Vec<Arc<str>>,
    lists: Vec<List>,
    drawings: usize,
    base: Look,
    /// Pictures that the file shows.
    used: std::cell::RefCell<std::collections::BTreeSet<usize>>,
}

fn roman(s: &str) -> Option<u64> {
    let v = |c| match c {
        'i' => Some(1),
        'v' => Some(5),
        'x' => Some(10),
        'l' => Some(50),
        'c' => Some(100),
        _ => None,
    };
    let n: Vec<i64> = s.chars().map(v).collect::<Option<_>>()?;
    let sum: i64 = n.iter().enumerate().map(|(i, x)| if n.get(i + 1).is_some_and(|y| y > x) { -x } else { *x }).sum();
    (sum > 0).then_some(sum as u64)
}

impl Writer<'_> {
    fn props(&self, l: &Look, full: bool) -> String {
        let mut s = String::new();
        if full || l.family != self.base.family {
            let f = escape(&l.family);
            let _ = write!(s, "<w:rFonts w:ascii=\"{f}\" w:hAnsi=\"{f}\" w:eastAsia=\"{f}\" w:cs=\"{f}\"/>");
        }
        if l.bold {
            s.push_str("<w:b/><w:bCs/>");
        }
        if l.italic {
            s.push_str("<w:i/><w:iCs/>");
        }
        if l.strike {
            s.push_str("<w:strike/>");
        }
        if l.color != [0; 3] {
            let _ = write!(s, "<w:color w:val=\"{}\"/>", hex(l.color));
        }
        if l.spacing != 0 {
            let _ = write!(s, "<w:spacing w:val=\"{}\"/>", l.spacing);
        }
        if l.scale != 100 && l.scale > 0 {
            let _ = write!(s, "<w:w w:val=\"{}\"/>", l.scale);
        }
        if full || l.size != self.base.size {
            let _ = write!(s, "<w:sz w:val=\"{0}\"/><w:szCs w:val=\"{0}\"/>", l.size);
        }
        if l.under {
            s.push_str("<w:u w:val=\"single\"/>");
        }
        if let Some(c) = l.shade {
            let _ = write!(s, "<w:shd w:val=\"clear\" w:color=\"auto\" w:fill=\"{}\"/>", hex(c));
        }
        match l.shift {
            1 => s.push_str("<w:vertAlign w:val=\"superscript\"/>"),
            2 => s.push_str("<w:vertAlign w:val=\"subscript\"/>"),
            _ => {}
        }
        s
    }

    fn list(&mut self, mark: &str, look: &Look, at: i64) -> usize {
        let core = mark.trim_matches(['(', ')', '.']);
        let value: Option<(&'static str, u64)> = if core.is_empty() || !core.chars().all(char::is_alphanumeric) {
            None
        } else if let Ok(n) = core.parse::<u64>() {
            Some(("decimal", n))
        } else {
            let c = core.chars().next().unwrap();
            let letter = (core.chars().count() == 1 && c.is_ascii_alphabetic()).then(|| (c.to_ascii_lowercase() as u8 - b'a') as u64 + 1);
            let upper = c.is_ascii_uppercase();
            // "i" follows "h" or starts a list of its own.
            let goes_on = letter.is_some_and(|n| self.lists.iter().rev().take(4).any(|l| l.kind == "lowerLetter" && l.last + 1 == n));
            match (roman(core), letter) {
                (Some(r), _) if !upper && !goes_on && (letter.is_none() || r == 1 || self.lists.iter().rev().take(4).any(|l| l.kind == "lowerRoman" && l.last + 1 == r)) => Some(("lowerRoman", r)),
                (_, Some(n)) => Some((if upper { "upperLetter" } else { "lowerLetter" }, n)),
                _ => None,
            }
        };
        let near = |l: &List| (l.at - at).abs() < 30;
        match value {
            Some((kind, n)) => {
                let text = mark.replacen(core, "%1", 1);
                if let Some(i) = self.lists.iter().rposition(|l| !l.bullet && l.kind == kind && l.text == text && near(l) && l.last + 1 == n && l.look == *look) {
                    self.lists[i].last = n;
                    return i;
                }
                self.lists.push(List { bullet: false, kind, text, look: look.clone(), start: n, last: n, at });
            }
            None => {
                if let Some(i) = self.lists.iter().position(|l| l.bullet && l.text == mark && l.look == *look && near(l)) {
                    return i;
                }
                self.lists.push(List { bullet: true, kind: "bullet", text: mark.to_string(), look: look.clone(), start: 1, last: 0, at });
            }
        }
        self.lists.len() - 1
    }

    fn para(&mut self, p: &Para, extra: &str, out: &mut String) {
        out.push_str("<w:p><w:pPr>");
        if p.heading > 0 {
            let _ = write!(out, "<w:pStyle w:val=\"Heading{}\"/>", p.heading);
        }
        out.push_str(if extra.starts_with("<w:pageBreakBefore/>") { "<w:pageBreakBefore/>" } else { "" });
        let sect = extra.strip_prefix("<w:pageBreakBefore/>").unwrap_or(extra);
        if let Some((m, look)) = &p.mark {
            let id = self.list(m, look, tw(p.left));
            let _ = write!(out, "<w:numPr><w:ilvl w:val=\"0\"/><w:numId w:val=\"{}\"/></w:numPr>", id + 1);
        }
        if !p.stops.is_empty() {
            out.push_str("<w:tabs>");
            let mut v = p.stops.clone();
            v.sort_by(|a, b| a.at.total_cmp(&b.at));
            v.dedup_by(|a, b| (a.at - b.at).abs() < 0.05);
            for s in v {
                let _ = write!(out, "<w:tab w:val=\"{}\"{} w:pos=\"{}\"/>", if s.right { "right" } else { "left" }, if s.dots { " w:leader=\"dot\"" } else { "" }, tw(s.at));
            }
            out.push_str("</w:tabs>");
        }
        if p.rtl {
            out.push_str("<w:bidi/>");
        }
        let (line, rule) = match p.pitch {
            Pitch::Times(k) => ((k * 240.0).round() as i64, "auto"),
            Pitch::Exact(v) => (tw(v).max(1), "exact"),
        };
        let _ = write!(out, "<w:spacing w:before=\"{}\" w:after=\"{}\" w:line=\"{line}\" w:lineRule=\"{rule}\"/>", tw(p.before), tw(p.after));
        let first = tw(p.first);
        if p.left != 0.0 || p.right != 0.0 || first != 0 || p.mark.is_some() {
            let _ = write!(out, "<w:ind w:left=\"{}\" w:right=\"{}\"", tw(p.left), tw(p.right));
            if first < 0 {
                let _ = write!(out, " w:hanging=\"{}\"/>", -first);
            } else {
                let _ = write!(out, " w:firstLine=\"{first}\"/>");
            }
        }
        match p.align {
            Align::Left => {}
            Align::Center => out.push_str("<w:jc w:val=\"center\"/>"),
            Align::Right => out.push_str("<w:jc w:val=\"right\"/>"),
            Align::Both => out.push_str("<w:jc w:val=\"both\"/>"),
        }
        let end = Look { under: false, strike: false, shift: 0, shade: None, link: None, scale: 100, spacing: 0, ..p.end.clone() };
        let _ = write!(out, "<w:rPr>{}</w:rPr>{sect}</w:pPr>", self.props(&end, p.heading > 0));
        if !p.floats.is_empty() {
            out.push_str("<w:r>");
            for f in &p.floats {
                self.float(f, out);
            }
            out.push_str("</w:r>");
        }
        for piece in &p.pieces {
            match piece {
                Piece::Text(t, l) => {
                    let link = l.link.as_ref().and_then(|u| address(u)).map(|u| Arc::<str>::from(u.as_str())).map(|u| {
                        self.links.iter().position(|x| *x == u).unwrap_or_else(|| {
                            self.links.push(u.clone());
                            self.links.len() - 1
                        })
                    });
                    if let Some(i) = link {
                        let _ = write!(out, "<w:hyperlink r:id=\"rLink{i}\">");
                    }
                    let _ = write!(out, "<w:r><w:rPr>{}{}</w:rPr>", self.props(l, p.heading > 0), if p.rtl { "<w:rtl/>" } else { "" });
                    // A soft hyphen has its own element.
                    for (i, part) in t.split('\u{ad}').enumerate() {
                        if i > 0 {
                            out.push_str("<w:softHyphen/>");
                        }
                        if !part.is_empty() {
                            let _ = write!(out, "<w:t xml:space=\"preserve\">{}</w:t>", escape(part));
                        }
                    }
                    out.push_str("</w:r>");
                    if link.is_some() {
                        out.push_str("</w:hyperlink>");
                    }
                }
                Piece::Tab => out.push_str("<w:r><w:tab/></w:r>"),
                Piece::Break => out.push_str("<w:r><w:br/></w:r>"),
                Piece::Page(l) => {
                    let r = self.props(l, p.heading > 0);
                    let n = self.page.number.unwrap_or(1);
                    let _ = write!(out, "<w:r><w:rPr>{r}</w:rPr><w:fldChar w:fldCharType=\"begin\"/></w:r><w:r><w:rPr>{r}</w:rPr><w:instrText xml:space=\"preserve\"> PAGE </w:instrText></w:r><w:r><w:rPr>{r}</w:rPr><w:fldChar w:fldCharType=\"separate\"/></w:r><w:r><w:rPr>{r}</w:rPr><w:t>{n}</w:t></w:r><w:r><w:rPr>{r}</w:rPr><w:fldChar w:fldCharType=\"end\"/></w:r>");
                }
                Piece::Pic(what, w, h) => {
                    let Some(id) = self.image(*what) else { continue };
                    self.drawings += 1;
                    let n = self.drawings;
                    let (w, h) = (emu(*w), emu(*h));
                    let _ = write!(out, "<w:r><w:drawing><wp:inline distT=\"0\" distB=\"0\" distL=\"0\" distR=\"0\"><wp:extent cx=\"{w}\" cy=\"{h}\"/><wp:docPr id=\"{n}\" name=\"Image {n}\"/>{}</wp:inline></w:drawing></w:r>", picture(id, n, w, h));
                }
            }
        }
        out.push_str("</w:p>");
    }

    fn image(&self, w: What) -> Option<usize> {
        let id = match w {
            What::Image(i) => Some(i),
            What::Fig(i) => self.page.figs[i].pic,
        };
        self.used.borrow_mut().extend(id);
        id
    }

    fn float(&mut self, f: &Float, out: &mut String) {
        let (w, h) = (emu(f.r.width()).max(1), emu(f.r.height()).max(1));
        let shape = |inner: String| format!("<a:graphic><a:graphicData uri=\"http://schemas.microsoft.com/office/word/2010/wordprocessingShape\">{inner}</a:graphicData></a:graphic>");
        self.drawings += 1;
        let n = self.drawings;
        let (mut x, mut y, mut w, mut h) = (emu(f.r.x0), emu(f.r.y0), w, h);
        let (graphic, name, native) = match &f.kind {
            Kind::Pic(what) => match self.image(*what) {
                Some(id) => (picture(id, n, w, h), "Image", true),
                None => return,
            },
            Kind::Area(c, alpha) => {
                let a = if *alpha < 0.995 { format!("<a:alpha val=\"{}\"/>", (alpha * 100_000.0) as u32) } else { String::new() };
                (shape(format!("<wps:wsp><wps:cNvSpPr/><wps:spPr><a:xfrm><a:off x=\"0\" y=\"0\"/><a:ext cx=\"{w}\" cy=\"{h}\"/></a:xfrm><a:prstGeom prst=\"rect\"><a:avLst/></a:prstGeom><a:solidFill><a:srgbClr val=\"{}\">{a}</a:srgbClr></a:solidFill><a:ln><a:noFill/></a:ln></wps:spPr><wps:bodyPr/></wps:wsp>", hex(*c))), "Rectangle", false)
            }
            Kind::Line(r) => {
                (x, y, w, h) = if r.across { (emu(r.from), emu(r.at), emu(r.to - r.from), 0) } else { (emu(r.at), emu(r.from), 0, emu(r.to - r.from)) };
                let dash = if r.dashed { "<a:prstDash val=\"dash\"/>" } else { "" };
                (shape(format!("<wps:wsp><wps:cNvCnPr/><wps:spPr><a:xfrm><a:off x=\"0\" y=\"0\"/><a:ext cx=\"{w}\" cy=\"{h}\"/></a:xfrm><a:prstGeom prst=\"line\"><a:avLst/></a:prstGeom><a:ln w=\"{}\"><a:solidFill><a:srgbClr val=\"{}\"/></a:solidFill>{dash}</a:ln></wps:spPr><wps:bodyPr/></wps:wsp>", emu(r.width), hex(r.color))), "Line", false)
            }
            Kind::Text(blocks) => {
                let mut inner = String::new();
                self.blocks(blocks, "", "", &mut inner);
                (shape(format!("<wps:wsp><wps:cNvSpPr txBox=\"1\"/><wps:spPr><a:xfrm><a:off x=\"0\" y=\"0\"/><a:ext cx=\"{w}\" cy=\"{h}\"/></a:xfrm><a:prstGeom prst=\"rect\"><a:avLst/></a:prstGeom><a:noFill/><a:ln><a:noFill/></a:ln></wps:spPr><wps:txbx><w:txbxContent>{inner}</w:txbxContent></wps:txbx><wps:bodyPr wrap=\"square\" lIns=\"0\" tIns=\"0\" rIns=\"0\" bIns=\"0\" anchor=\"t\"><a:noAutofit/></wps:bodyPr></wps:wsp>")), "Text", false)
            }
        };
        let behind = u8::from(f.behind);
        let drawing = format!("<w:drawing><wp:anchor distT=\"0\" distB=\"0\" distL=\"0\" distR=\"0\" simplePos=\"0\" relativeHeight=\"{}\" behindDoc=\"{behind}\" locked=\"0\" layoutInCell=\"1\" allowOverlap=\"1\"><wp:simplePos x=\"0\" y=\"0\"/><wp:positionH relativeFrom=\"page\"><wp:posOffset>{x}</wp:posOffset></wp:positionH><wp:positionV relativeFrom=\"page\"><wp:posOffset>{y}</wp:posOffset></wp:positionV><wp:extent cx=\"{w}\" cy=\"{h}\"/><wp:effectExtent l=\"0\" t=\"0\" r=\"0\" b=\"0\"/><wp:wrapNone/><wp:docPr id=\"{n}\" name=\"{name} {n}\"/><wp:cNvGraphicFramePr/>{graphic}</wp:anchor></w:drawing>", f.z as usize + 2);
        if native {
            out.push_str(&drawing);
        } else {
            let _ = write!(out, "<mc:AlternateContent><mc:Choice Requires=\"wps\">{drawing}</mc:Choice></mc:AlternateContent>");
        }
    }

    fn table(&mut self, t: &Grid, out: &mut String) {
        let total: f64 = t.widths.iter().sum();
        let _ = write!(
            out,
            "<w:tbl><w:tblPr><w:tblW w:w=\"{}\" w:type=\"dxa\"/><w:tblInd w:w=\"{}\" w:type=\"dxa\"/><w:tblLayout w:type=\"fixed\"/><w:tblCellMar><w:top w:w=\"0\" w:type=\"dxa\"/><w:left w:w=\"{}\" w:type=\"dxa\"/><w:bottom w:w=\"0\" w:type=\"dxa\"/><w:right w:w=\"{}\" w:type=\"dxa\"/></w:tblCellMar></w:tblPr><w:tblGrid>",
            tw(total), tw(t.x), tw(t.pad.0), tw(t.pad.1)
        );
        for w in &t.widths {
            let _ = write!(out, "<w:gridCol w:w=\"{}\"/>", tw(*w));
        }
        out.push_str("</w:tblGrid>");
        for y in 0..t.heights.len() {
            let _ = write!(out, "<w:tr><w:trPr><w:trHeight w:val=\"{}\" w:hRule=\"atLeast\"/></w:trPr>", tw(t.heights[y]));
            let mut row: Vec<_> = t.cells.iter().filter(|c| c.y <= y && y < c.y + c.rows).collect();
            row.sort_by_key(|c| c.x);
            for c in row {
                let w: f64 = t.widths[c.x..c.x + c.cols].iter().sum();
                let _ = write!(out, "<w:tc><w:tcPr><w:tcW w:w=\"{}\" w:type=\"dxa\"/>", tw(w));
                if c.cols > 1 {
                    let _ = write!(out, "<w:gridSpan w:val=\"{}\"/>", c.cols);
                }
                if c.rows > 1 {
                    out.push_str(if y == c.y { "<w:vMerge w:val=\"restart\"/>" } else { "<w:vMerge/>" });
                }
                out.push_str("<w:tcBorders>");
                for (side, b) in ["top", "left", "bottom", "right"].iter().zip(&c.borders) {
                    out.push_str(&border(side, *b));
                }
                out.push_str("</w:tcBorders>");
                if let Some(f) = c.fill {
                    let _ = write!(out, "<w:shd w:val=\"clear\" w:color=\"auto\" w:fill=\"{}\"/>", hex(f));
                }
                out.push_str("</w:tcPr>");
                if y > c.y || c.blocks.is_empty() {
                    let mut e = spacer(1.0);
                    if y == c.y {
                        // An empty cell is ready to be filled.
                        e.end = self.base.clone();
                        e.pitch = Pitch::Times(1.0);
                        if (self.base.size as f64) * 0.62 > t.heights[y] {
                            e.pitch = Pitch::Exact(t.heights[y].max(2.0) - 1.0);
                        }
                    }
                    self.para(&e, "", out);
                } else {
                    self.blocks(&c.blocks, "", "", out);
                }
                out.push_str("</w:tc>");
            }
            out.push_str("</w:tr>");
        }
        out.push_str("</w:tbl>");
    }

    fn blocks(&mut self, list: &[Block], first: &str, last: &str, out: &mut String) {
        for (i, b) in list.iter().enumerate() {
            let mut extra = if i == 0 { first.to_string() } else { String::new() };
            if i + 1 == list.len() && matches!(b, Block::Para(_)) {
                extra.push_str(last);
            }
            match b {
                // An empty paragraph that ends a section has no height.
                Block::Para(p) if i + 1 == list.len() && !last.is_empty() && p.pieces.is_empty() => {
                    self.para(p, if i == 0 { first } else { "" }, out);
                    self.para(&spacer(0.7), last, out);
                }
                Block::Para(p) => self.para(p, &extra, out),
                Block::Table(t) => {
                    self.table(t, out);
                    // Two tables in a row would become one, and a table never ends a section.
                    if !matches!(list.get(i + 1), Some(Block::Para(_))) {
                        self.para(&spacer(0.7), if i + 1 == list.len() { last } else { "" }, out);
                    }
                }
                Block::NextColumn => {
                    let mut s = String::new();
                    self.para(&spacer(0.7), "", &mut s);
                    out.push_str(&s.replace("</w:pPr>", "</w:pPr><w:r><w:rPr><w:sz w:val=\"2\"/></w:rPr><w:br w:type=\"column\"/></w:r>"));
                }
            }
        }
        if list.is_empty() {
            self.para(&spacer(0.7), &format!("{first}{last}"), out);
        }
    }
}

fn picture(id: usize, n: usize, w: i64, h: i64) -> String {
    format!("<a:graphic><a:graphicData uri=\"http://schemas.openxmlformats.org/drawingml/2006/picture\"><pic:pic><pic:nvPicPr><pic:cNvPr id=\"{n}\" name=\"Image {n}\"/><pic:cNvPicPr/></pic:nvPicPr><pic:blipFill><a:blip r:embed=\"rImg{id}\"/><a:stretch><a:fillRect/></a:stretch></pic:blipFill><pic:spPr><a:xfrm><a:off x=\"0\" y=\"0\"/><a:ext cx=\"{w}\" cy=\"{h}\"/></a:xfrm><a:prstGeom prst=\"rect\"><a:avLst/></a:prstGeom></pic:spPr></pic:pic></a:graphicData></a:graphic>")
}

fn border(side: &str, b: Option<Border>) -> String {
    match b {
        Some(b) => format!("<w:{side} w:val=\"{}\" w:sz=\"{}\" w:space=\"0\" w:color=\"{}\"/>", if b.dashed { "dashed" } else { "single" }, (b.width * 8.0).round().clamp(2.0, 96.0), hex(b.color)),
        None => format!("<w:{side} w:val=\"nil\"/>"),
    }
}

pub fn save(book: &Book, layout: &Layout, title: &str) -> Result<Vec<u8>> {
    // The look of most of the text is the one of the document.
    let mut looks: HashMap<(&str, u32), usize> = HashMap::new();
    for l in book.pages.iter().flat_map(|p| &p.glyphs) {
        *looks.entry((&*layout.fonts[l.font], (l.size * 2.0).round() as u32)).or_default() += 1;
    }
    let base = looks.into_iter().max_by_key(|(k, n)| (*n, k.1)).map_or(("Calibri", 22), |l| l.0);
    let base = Look { family: base.0.into(), size: base.1.max(2), scale: 100, ..Default::default() };
    let empty = Page::default();
    let mut w = Writer { book, page: layout.pages.first().unwrap_or(&empty), links: Vec::new(), lists: Vec::new(), drawings: 0, base: base.clone(), used: Default::default() };

    // One section for the pages that share their format, their columns and their headers.
    struct Section {
        page: usize,
        cols: Vec<(f64, f64)>,
        continuous: bool,
        blocks: Vec<(usize, Vec<Block>)>,
    }
    let mut sections: Vec<Section> = Vec::new();
    for (i, p) in layout.pages.iter().enumerate() {
        for (j, b) in p.bands.iter().enumerate() {
            if j == 0 && let Some(s) = sections.last_mut() {
                let q = &layout.pages[s.page];
                let near = |a: f64, b: f64| (a - b).abs() < 0.6;
                let alike = near(p.w, q.w)
                    && near(p.h, q.h)
                    && s.cols.len() == b.cols.len()
                    && s.cols.iter().zip(&b.cols).all(|(a, b)| near(a.0, b.0) && near(a.1, b.1))
                    && near(p.margins[0], q.margins[0])
                    && near(p.margins[2], q.margins[2])
                    && p.head.key == q.head.key
                    && p.foot.key == q.foot.key
                    && p.number.is_some() == q.number.is_some()
                    && p.number.zip(q.number).is_none_or(|(a, b)| a - b == i as i64 - s.page as i64)
                    && !s.continuous;
                if alike {
                    s.blocks.push((i, b.blocks.clone()));
                    continue;
                }
            }
            sections.push(Section { page: i, cols: b.cols.clone(), continuous: j > 0, blocks: vec![(i, b.blocks.clone())] });
        }
    }

    let running = [layout.pages.iter().any(|p| !p.head.blocks.is_empty()), layout.pages.iter().any(|p| !p.foot.blocks.is_empty())];
    let mut parts: Vec<(String, String)> = Vec::new();
    let mut made: HashMap<(bool, String), usize> = HashMap::new();
    let mut body = String::new();
    let count = sections.len();
    for (n, s) in sections.iter().enumerate() {
        let p = &layout.pages[s.page];
        let mut sect = String::from("<w:sectPr>");
        if !s.continuous {
            for (top, h) in [(true, &p.head), (false, &p.foot)] {
                if !running[usize::from(!top)] {
                    continue;
                }
                let key = (top, format!("{:?}{:?}", h.key, h.blocks.len()));
                let id = match made.get(&key) {
                    Some(i) => *i,
                    None => {
                        w.page = p;
                        let mut x = String::new();
                        w.blocks(&h.blocks, "", "", &mut x);
                        let tag = if top { "hdr" } else { "ftr" };
                        parts.push((format!("{}{}", if top { "header" } else { "footer" }, parts.len() + 1), format!("{XML}<w:{tag} {NS} mc:Ignorable=\"\">{x}</w:{tag}>")));
                        made.insert(key, parts.len() - 1);
                        parts.len() - 1
                    }
                };
                let _ = write!(sect, "<w:{0}Reference w:type=\"default\" r:id=\"r{1}\"/>", if top { "header" } else { "footer" }, parts[id].0);
            }
        }
        let pages = &s.blocks;
        // The margins that suit every page of the section.
        let top = pages.iter().map(|b| layout.pages[b.0].margins[1]).fold(f64::MAX, f64::min);
        let bottom = pages.iter().map(|b| layout.pages[b.0].margins[3]).fold(f64::MAX, f64::min);
        let m = &p.margins;
        let _ = write!(sect, "<w:type w:val=\"{}\"/>", if s.continuous { "continuous" } else { "nextPage" });
        let _ = write!(
            sect,
            "<w:pgSz w:w=\"{}\" w:h=\"{}\"{}/><w:pgMar w:top=\"{}\" w:right=\"{}\" w:bottom=\"{}\" w:left=\"{}\" w:header=\"{}\" w:footer=\"{}\" w:gutter=\"0\"/>",
            tw(p.w), tw(p.h), if p.w > p.h { " w:orient=\"landscape\"" } else { "" }, tw(top), tw(m[2]), tw(bottom), tw(m[0]),
            tw(if p.head.blocks.is_empty() { (top / 2.0).min(36.0) } else { p.head.distance }), tw(if p.foot.blocks.is_empty() { (bottom / 2.0).min(36.0) } else { p.foot.distance })
        );
        if !s.continuous && let Some(k) = p.number && (n == 0 && k != 1 || n > 0 && sections[..n].iter().rfind(|s| !s.continuous).is_some_and(|q| layout.pages[q.page].number.map(|x| x + (s.page - q.page) as i64) != Some(k))) {
            let _ = write!(sect, "<w:pgNumType w:start=\"{k}\"/>");
        }
        if s.cols.len() > 1 {
            let _ = write!(sect, "<w:cols w:num=\"{}\" w:equalWidth=\"0\">", s.cols.len());
            for (i, c) in s.cols.iter().enumerate() {
                let space = s.cols.get(i + 1).map_or(0.0, |d| d.0 - c.1);
                let _ = write!(sect, "<w:col w:w=\"{}\" w:space=\"{}\"/>", tw(c.1 - c.0), tw(space));
            }
            sect.push_str("</w:cols>");
        } else {
            sect.push_str("<w:cols w:space=\"720\"/>");
        }
        sect.push_str("</w:sectPr>");
        for (k, (page, blocks)) in pages.iter().enumerate() {
            w.page = &layout.pages[*page];
            let first = if k > 0 { "<w:pageBreakBefore/>" } else { "" };
            let last = if k + 1 == pages.len() && n + 1 < count { sect.as_str() } else { "" };
            let mut blocks = blocks.clone();
            // The page starts where its own first line stands.
            let shift = layout.pages[*page].margins[1] - top;
            if !s.continuous && shift > 0.7 {
                let mut gap = spacer(shift);
                if let Some(Block::Para(q)) = blocks.first_mut() {
                    gap.floats = std::mem::take(&mut q.floats);
                }
                blocks.insert(0, Block::Para(gap));
            }
            w.blocks(&blocks, first, last, &mut body);
        }
        if n + 1 == count {
            body.push_str(&sect);
        }
    }

    let mut pkg = PackageWriter::new();
    let wml = "application/vnd.openxmlformats-officedocument.wordprocessingml";
    let mut types = format!("{XML}<Types xmlns=\"http://schemas.openxmlformats.org/package/2006/content-types\"><Default Extension=\"rels\" ContentType=\"application/vnd.openxmlformats-package.relationships+xml\"/><Default Extension=\"xml\" ContentType=\"application/xml\"/><Default Extension=\"png\" ContentType=\"image/png\"/><Default Extension=\"jpg\" ContentType=\"image/jpeg\"/><Default Extension=\"gif\" ContentType=\"image/gif\"/>");
    for (part, kind) in [("document", "document.main"), ("styles", "styles"), ("numbering", "numbering"), ("settings", "settings")] {
        let _ = write!(types, "<Override PartName=\"/word/{part}.xml\" ContentType=\"{wml}.{kind}+xml\"/>");
    }
    for (name, _) in &parts {
        let _ = write!(types, "<Override PartName=\"/word/{name}.xml\" ContentType=\"{wml}.{}+xml\"/>", &name[..6]);
    }
    types.push_str("<Override PartName=\"/docProps/core.xml\" ContentType=\"application/vnd.openxmlformats-package.core-properties+xml\"/></Types>");
    pkg.add("[Content_Types].xml", types.as_bytes())?;
    let rels_ns = "http://schemas.openxmlformats.org/package/2006/relationships";
    pkg.add("_rels/.rels", format!("{XML}<Relationships xmlns=\"{rels_ns}\"><Relationship Id=\"rId1\" Type=\"{REL}/officeDocument\" Target=\"word/document.xml\"/><Relationship Id=\"rId2\" Type=\"{rels_ns}/metadata/core-properties\" Target=\"docProps/core.xml\"/></Relationships>").as_bytes())?;
    pkg.add("docProps/core.xml", format!("{XML}<cp:coreProperties xmlns:cp=\"http://schemas.openxmlformats.org/package/2006/metadata/core-properties\" xmlns:dc=\"http://purl.org/dc/elements/1.1/\" xmlns:dcterms=\"http://purl.org/dc/terms/\" xmlns:xsi=\"http://www.w3.org/2001/XMLSchema-instance\"><dc:title>{}</dc:title><dc:creator>{}</dc:creator><dcterms:created xsi:type=\"dcterms:W3CDTF\">{}</dcterms:created></cp:coreProperties>",
        escape(w.book.title.as_deref().unwrap_or(title)), escape(w.book.author.as_deref().unwrap_or("")), epub::now_iso()).as_bytes())?;
    let mut shared = String::new();
    for i in w.used.borrow().iter().copied() {
        let p = &book.images[i];
        let _ = write!(shared, "<Relationship Id=\"rImg{i}\" Type=\"{REL}/image\" Target=\"media/image{}.{}\"/>", i + 1, p.ext);
        pkg.add(&format!("word/media/image{}.{}", i + 1, p.ext), &p.data)?;
    }
    for (i, l) in w.links.iter().enumerate() {
        let _ = write!(shared, "<Relationship Id=\"rLink{i}\" Type=\"{REL}/hyperlink\" Target=\"{}\" TargetMode=\"External\"/>", escape(l));
    }
    let mut rels = String::new();
    for part in ["styles", "numbering", "settings"] {
        let _ = write!(rels, "<Relationship Id=\"r{part}\" Type=\"{REL}/{part}\" Target=\"{part}.xml\"/>");
    }
    for (name, xml) in &parts {
        let _ = write!(rels, "<Relationship Id=\"r{name}\" Type=\"{REL}/{}\" Target=\"{name}.xml\"/>", &name[..6]);
        pkg.add(&format!("word/{name}.xml"), xml.replace(" mc:Ignorable=\"\"", "").as_bytes())?;
        pkg.add(&format!("word/_rels/{name}.xml.rels"), format!("{XML}<Relationships xmlns=\"{rels_ns}\">{shared}</Relationships>").as_bytes())?;
    }
    pkg.add("word/_rels/document.xml.rels", format!("{XML}<Relationships xmlns=\"{rels_ns}\">{rels}{shared}</Relationships>").as_bytes())?;
    pkg.add("word/settings.xml", format!("{XML}<w:settings {NS}><w:defaultTabStop w:val=\"720\"/><w:compat><w:compatSetting w:name=\"compatibilityMode\" w:uri=\"http://schemas.microsoft.com/office/word\" w:val=\"15\"/></w:compat></w:settings>").as_bytes())?;

    let mut num = format!("{XML}<w:numbering {NS}>");
    for (i, l) in w.lists.iter().enumerate() {
        let _ = write!(num, "<w:abstractNum w:abstractNumId=\"{i}\"><w:multiLevelType w:val=\"singleLevel\"/><w:lvl w:ilvl=\"0\"><w:start w:val=\"{}\"/><w:numFmt w:val=\"{}\"/><w:lvlText w:val=\"{}\"/><w:lvlJc w:val=\"left\"/><w:pPr><w:ind w:left=\"{}\" w:hanging=\"360\"/></w:pPr><w:rPr>{}</w:rPr></w:lvl></w:abstractNum>", l.start, l.kind, escape(&l.text), l.at.max(0), w.props(&l.look, true));
    }
    for i in 0..w.lists.len() {
        let _ = write!(num, "<w:num w:numId=\"{}\"><w:abstractNumId w:val=\"{i}\"/></w:num>", i + 1);
    }
    num.push_str("</w:numbering>");
    pkg.add("word/numbering.xml", num.as_bytes())?;

    let font = escape(&base.family);
    let mut styles = format!("{XML}<w:styles {NS}><w:docDefaults><w:rPrDefault><w:rPr><w:rFonts w:ascii=\"{font}\" w:hAnsi=\"{font}\" w:cs=\"{font}\" w:eastAsia=\"{font}\"/><w:sz w:val=\"{0}\"/><w:szCs w:val=\"{0}\"/></w:rPr></w:rPrDefault><w:pPrDefault><w:pPr><w:widowControl w:val=\"0\"/><w:spacing w:before=\"0\" w:after=\"0\" w:line=\"240\" w:lineRule=\"auto\"/></w:pPr></w:pPrDefault></w:docDefaults><w:style w:type=\"paragraph\" w:default=\"1\" w:styleId=\"Normal\"><w:name w:val=\"Normal\"/><w:qFormat/></w:style>", base.size);
    for n in 1..=3 {
        // The look of the first title of this level.
        let look = layout.pages.iter().flat_map(|p| &p.bands).flat_map(|b| &b.blocks).find_map(|b| match b {
            Block::Para(p) if p.heading == n => Some(p.end.clone()),
            _ => None,
        });
        let look = look.map(|l| w.props(&Look { scale: 100, spacing: 0, bold: false, italic: false, under: false, link: None, shade: None, ..l }, true)).unwrap_or_default();
        let _ = write!(styles, "<w:style w:type=\"paragraph\" w:styleId=\"Heading{n}\"><w:name w:val=\"heading {n}\"/><w:basedOn w:val=\"Normal\"/><w:next w:val=\"Normal\"/><w:qFormat/><w:pPr><w:outlineLvl w:val=\"{}\"/></w:pPr><w:rPr>{look}</w:rPr></w:style>", n - 1);
    }
    styles.push_str("</w:styles>");
    pkg.add("word/styles.xml", styles.as_bytes())?;
    pkg.add("word/document.xml", format!("{XML}<w:document {NS}><w:body>{body}</w:body></w:document>").as_bytes())?;
    pkg.finish()
}
