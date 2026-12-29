//! OpenDocument text (.odt), read and write.

use super::*;
use crate::{Result, invalid};
use html_write::safe_link;
use roxmltree::Node;
use std::collections::HashMap;
use xml::{Package, PackageWriter, attr, child, elements, escape};

#[derive(Clone, Default)]
struct Named {
    parent: Option<String>,
    run: Vec<(String, String)>,
    para: Vec<(String, String)>,
    fill: Option<[u8; 3]>,
}

struct Reader {
    doc: Document,
    pkg: Package,
    styles: HashMap<String, Named>,
    ordered: HashMap<String, Vec<bool>>,
}

fn length(v: &str) -> Option<f32> {
    let end = v.find(|c: char| c.is_ascii_alphabetic() || c == '%')?;
    let n: f32 = v[..end].parse().ok()?;
    Some(match &v[end..] {
        "cm" => n * 28.346,
        "mm" => n * 2.8346,
        "in" => n * 72.0,
        "pt" => n,
        "px" => n * 0.75,
        _ => return None,
    })
}

pub fn read(data: Vec<u8>) -> Result<Document> {
    let mut pkg = Package::open(data)?;
    let content = pkg.text("content.xml").ok_or_else(|| invalid("not an OpenDocument file"))?;
    let common = pkg.text("styles.xml");
    let meta = pkg.text("meta.xml");
    let mut r = Reader { doc: Document::default(), pkg, styles: HashMap::new(), ordered: HashMap::new() };
    if let Some(s) = common
        && let Ok(t) = xml::parse(&s)
    {
        r.read_styles(t.root_element());
        if let Some(p) = t.descendants().find(|n| n.tag_name().name() == "page-layout-properties") {
            let g = |n: &str| attr(p, n).and_then(length);
            let d = Page::default();
            let m = g("margin");
            r.doc.meta.page = Some(Page {
                width: g("page-width").unwrap_or(d.width),
                height: g("page-height").unwrap_or(d.height),
                top: g("margin-top").or(m).unwrap_or(d.top),
                right: g("margin-right").or(m).unwrap_or(d.right),
                bottom: g("margin-bottom").or(m).unwrap_or(d.bottom),
                left: g("margin-left").or(m).unwrap_or(d.left),
            });
        }
    }
    if let Some(s) = meta
        && let Ok(t) = xml::parse(&s)
    {
        for n in t.descendants().filter(|n| n.is_element()) {
            let v = n.text().map(str::to_string);
            match n.tag_name().name() {
                "title" => r.doc.meta.title = v,
                "initial-creator" => r.doc.meta.author = v,
                "language" => r.doc.meta.lang = v,
                _ => {}
            }
        }
    }
    let tree = xml::parse(&content)?;
    r.read_styles(tree.root_element());
    let body = tree
        .descendants()
        .find(|n| matches!(n.tag_name().name(), "text" | "presentation") && n.parent().is_some_and(|p| p.tag_name().name() == "body"))
        .ok_or_else(|| invalid("empty OpenDocument file"))?;
    let blocks = r.blocks(body, 0, None);
    r.doc.blocks = blocks;
    Ok(r.doc)
}

impl Reader {
    fn read_styles(&mut self, root: Node) {
        for n in root.descendants().filter(|n| n.is_element()) {
            match n.tag_name().name() {
                "style" => {
                    let Some(name) = attr(n, "name") else { continue };
                    let pairs = |tag: &str| -> Vec<(String, String)> {
                        child(n, tag)
                            .map(|p| p.attributes().map(|a| (a.name().to_string(), a.value().to_string())).collect())
                            .unwrap_or_default()
                    };
                    let s = Named {
                        parent: attr(n, "parent-style-name").map(str::to_string),
                        run: pairs("text-properties"),
                        para: pairs("paragraph-properties"),
                        fill: child(n, "table-cell-properties").and_then(|p| attr(p, "background-color")).and_then(parse_color),
                    };
                    self.styles.insert(name.to_string(), s);
                }
                "list-style" => {
                    let levels = elements(n).map(|l| l.tag_name().name() == "list-level-style-number").collect();
                    self.ordered.insert(attr(n, "name").unwrap_or("").to_string(), levels);
                }
                _ => {}
            }
        }
    }

    fn chain(&self, name: &str) -> Vec<&Named> {
        let mut out = Vec::new();
        let mut cur = self.styles.get(name);
        while let Some(s) = cur {
            out.push(s);
            if out.len() > 20 {
                break;
            }
            cur = s.parent.as_ref().and_then(|p| self.styles.get(p));
        }
        out.reverse();
        out
    }

    fn run_style(&self, name: Option<&str>, base: &Style) -> Style {
        let mut st = base.clone();
        for s in name.map(|n| self.chain(n)).unwrap_or_default() {
            for (k, v) in &s.run {
                match k.as_str() {
                    "font-weight" => st.bold = v == "bold" || v.parse::<u32>().is_ok_and(|w| w >= 600),
                    "font-style" => st.italic = v != "normal",
                    "text-underline-style" => st.underline = v != "none",
                    "text-line-through-style" | "text-line-through-type" => st.strike = v != "none",
                    "text-position" => {
                        st.sup = v.starts_with("super") || v.trim_start().starts_with(|c: char| c.is_ascii_digit() && c != '0');
                        st.sub = v.starts_with("sub") || v.starts_with('-');
                    }
                    "color" => st.color = parse_color(v),
                    "background-color" => st.highlight = parse_color(v),
                    "font-size" => st.size = length(v).or(st.size),
                    "font-name" | "font-family" => {
                        st.code |= ["Mono", "Courier", "Consolas", "Menlo"].iter().any(|m| v.contains(m));
                    }
                    _ => {}
                }
            }
        }
        st
    }

    fn para_fmt(&self, name: Option<&str>) -> ParaFmt {
        let mut f = ParaFmt::default();
        for s in name.map(|n| self.chain(n)).unwrap_or_default() {
            for (k, v) in &s.para {
                match k.as_str() {
                    "text-align" => {
                        f.align = match v.as_str() {
                            "center" => Align::Center,
                            "end" | "right" => Align::Right,
                            "justify" => Align::Justify,
                            _ => Align::Auto,
                        }
                    }
                    "margin-top" => f.before = length(v),
                    "margin-bottom" => f.after = length(v),
                    "margin-left" => f.indent = length(v).unwrap_or(0.0),
                    "text-indent" => f.first = length(v).unwrap_or(0.0),
                    _ => {}
                }
            }
        }
        f
    }

    fn blocks(&mut self, parent: Node, depth: usize, list: Option<&str>) -> Vec<Block> {
        let mut out = Vec::new();
        if depth > 60 {
            return out;
        }
        for n in elements(parent) {
            let style = attr(n, "style-name");
            match n.tag_name().name() {
                "h" => {
                    let level = attr(n, "outline-level").and_then(|l| l.parse().ok()).unwrap_or(1u8).clamp(1, 6);
                    let mut inlines = Vec::new();
                    let base = self.run_style(style, &Style::default());
                    self.inlines(n, &base, &None, &mut inlines);
                    if !inlines.is_empty() {
                        out.push(Block::Heading { level, inlines, fmt: self.para_fmt(style) });
                    }
                }
                "p" => {
                    if style.is_some_and(|s| self.chain(s).iter().any(|c| c.para.iter().any(|(k, v)| k == "break-before" && v == "page")))
                        && !out.is_empty()
                    {
                        out.push(Block::PageBreak);
                    }
                    let mut inlines = Vec::new();
                    let base = self.run_style(style, &Style::default());
                    self.inlines(n, &base, &None, &mut inlines);
                    let named = |x: &str| {
                        style == Some(x) || style.and_then(|s| self.styles.get(s)).is_some_and(|s| s.parent.as_deref() == Some(x))
                    };
                    if named("Title") {
                        out.push(Block::Heading { level: 1, inlines, fmt: self.para_fmt(style) });
                    } else if named("Preformatted_20_Text") {
                        let text = plain(&inlines);
                        match out.last_mut() {
                            Some(Block::Code { text: t, .. }) => {
                                t.push('\n');
                                t.push_str(&text);
                            }
                            _ => out.push(Block::Code { lang: None, text }),
                        }
                    } else if named("Horizontal_20_Line") {
                        out.push(Block::Rule);
                    } else if named("Quotations") {
                        let b = Block::para(inlines);
                        match out.last_mut() {
                            Some(Block::Quote(q)) => q.push(b),
                            _ => out.push(Block::Quote(vec![b])),
                        }
                    } else if inlines.len() == 1 && matches!(inlines[0], Inline::Image(_)) {
                        markdown::push_para(&mut out, inlines);
                    } else {
                        out.push(Block::Para { inlines, fmt: self.para_fmt(style) });
                    }
                }
                "list" => {
                    let name = style.or(list).map(str::to_string);
                    let level = n.ancestors().skip(1).filter(|a| a.tag_name().name() == "list").count();
                    let ordered = name
                        .as_ref()
                        .and_then(|s| self.ordered.get(s))
                        .and_then(|l| l.get(level).or(l.last()))
                        .copied()
                        .unwrap_or(false);
                    let start = elements(n).next().and_then(|i| attr(i, "start-value")?.parse().ok()).unwrap_or(1);
                    let items: Vec<Vec<Block>> = elements(n)
                        .filter(|i| matches!(i.tag_name().name(), "list-item" | "list-header"))
                        .map(|i| {
                            let mut b = self.blocks(i, depth + 1, name.as_deref());
                            for b in &mut b {
                                if let Block::Para { fmt, .. } = b {
                                    fmt.indent = 0.0;
                                    fmt.first = 0.0;
                                }
                            }
                            b
                        })
                        .collect();
                    out.push(Block::List { start: ordered.then_some(start), items });
                }
                "table" => {
                    let t = self.table(n, depth);
                    if !t.rows.is_empty() {
                        out.push(Block::Table(t));
                    }
                }
                "section" | "index-body" | "table-of-content" | "page" | "text-box" | "frame" | "g" => {
                    if n.tag_name().name() == "page" && !out.is_empty() {
                        out.push(Block::PageBreak);
                    }
                    if let Some(i) = child(n, "image") {
                        match self.image(n, i) {
                            Some(r) => out.push(Block::Image(r)),
                            None => self.object(n),
                        }
                    } else {
                        self.object(n);
                        out.extend(self.blocks(n, depth + 1, list));
                    }
                }
                _ => {}
            }
        }
        out
    }

    fn table(&mut self, n: Node, depth: usize) -> Table {
        let mut t = Table::default();
        let rows: Vec<(Node, bool)> = elements(n)
            .flat_map(|r| match r.tag_name().name() {
                "table-header-rows" => elements(r).map(|r| (r, true)).collect::<Vec<_>>(),
                "table-rows" | "table-row-group" => elements(r).map(|r| (r, false)).collect(),
                _ => vec![(r, false)],
            })
            .filter(|(r, _)| r.tag_name().name() == "table-row")
            .collect();
        for (tr, head) in rows {
            if t.rows.is_empty() {
                t.header = head;
            }
            let mut row = Vec::new();
            for c in elements(tr).filter(|c| c.tag_name().name() == "table-cell") {
                let num = |a: &str| attr(c, a).and_then(|v| v.parse::<u16>().ok()).unwrap_or(1).clamp(1, 500);
                let mut cell = Cell::new(self.blocks(c, depth + 1, None));
                cell.colspan = num("number-columns-spanned");
                cell.rowspan = num("number-rows-spanned");
                cell.fill = attr(c, "style-name").and_then(|s| self.styles.get(s)).and_then(|s| s.fill);
                for _ in 0..num("number-columns-repeated").min(64) {
                    row.push(cell.clone());
                }
            }
            t.rows.push(row);
        }
        t
    }

    /// A chart or an equation, kept in a folder of its own, that has no picture to show instead.
    fn object(&mut self, frame: Node) {
        let Some(path) = child(frame, "object").and_then(|o| attr(o, "href")) else { return };
        let Some(text) = self.pkg.text(&format!("{}/content.xml", path.trim_start_matches("./").trim_end_matches('/'))) else { return };
        let Ok(t) = xml::parse(&text) else { return };
        if t.root_element().tag_name().name() == "math" {
            self.doc.lost.equations += 1;
        } else if t.descendants().any(|n| n.tag_name().name() == "chart") {
            self.doc.lost.charts += 1;
        }
    }

    fn image(&mut self, frame: Node, image: Node) -> Option<ImageRef> {
        let data = match attr(image, "href") {
            Some(h) => self.pkg.bytes(h.trim_start_matches("./"))?,
            None => html_read::base64_decode(child(image, "binary-data")?.text()?)?,
        };
        let id = self.doc.add_image(data)?;
        let alt = child(frame, "desc").or_else(|| child(frame, "title")).and_then(|n| n.text()).unwrap_or("").to_string();
        Some(ImageRef { id, width: attr(frame, "width").and_then(length), height: attr(frame, "height").and_then(length), alt })
    }

    fn inlines(&mut self, parent: Node, style: &Style, link: &Option<Arc<str>>, out: &mut Vec<Inline>) {
        for n in parent.children() {
            if n.is_text() {
                // White space collapses as in HTML; real spaces are written as <text:s/>.
                let raw = n.text().unwrap_or("");
                let mut s = String::with_capacity(raw.len());
                for c in raw.chars() {
                    if matches!(c, ' ' | '\n' | '\t' | '\r') {
                        if !s.ends_with(' ') {
                            s.push(' ');
                        }
                    } else {
                        s.push(c);
                    }
                }
                if out.is_empty() {
                    s = s.trim_start().to_string();
                }
                push_text(out, &s, style, link);
                continue;
            }
            match n.tag_name().name() {
                "span" => {
                    let st = self.run_style(attr(n, "style-name"), style);
                    self.inlines(n, &st, link, out);
                }
                "a" => {
                    let l = attr(n, "href").filter(|h| !h.starts_with('#')).map(Arc::from).or_else(|| link.clone());
                    self.inlines(n, style, &l, out);
                }
                "s" => {
                    let k = attr(n, "c").and_then(|c| c.parse::<usize>().ok()).unwrap_or(1).min(200);
                    push_text(out, &" ".repeat(k), style, link);
                }
                "tab" => push_text(out, "\u{2003}", style, link),
                "line-break" => out.push(Inline::Break),
                "frame" => {
                    if let Some(i) = child(n, "image") {
                        match self.image(n, i) {
                            Some(r) => out.push(Inline::Image(r)),
                            None => self.object(n),
                        }
                    } else if let Some(b) = child(n, "text-box") {
                        for p in elements(b) {
                            self.inlines(p, style, link, out);
                        }
                    } else {
                        self.object(n);
                    }
                }
                "note" => {
                    if let Some(b) = child(n, "note-body") {
                        let mut v = Vec::new();
                        for p in elements(b) {
                            self.inlines(p, &Style::default(), &None, &mut v);
                        }
                        out.push(Inline::Note(v));
                    }
                }
                "annotation" | "tracked-changes" | "" => {}
                "page-number" => out.push(Inline::PageNumber),
                _ => self.inlines(n, style, link, out),
            }
        }
    }
}

// ---------------------------------------------------------------- writer

const NS: &str = "xmlns:office=\"urn:oasis:names:tc:opendocument:xmlns:office:1.0\" xmlns:style=\"urn:oasis:names:tc:opendocument:xmlns:style:1.0\" xmlns:text=\"urn:oasis:names:tc:opendocument:xmlns:text:1.0\" xmlns:table=\"urn:oasis:names:tc:opendocument:xmlns:table:1.0\" xmlns:draw=\"urn:oasis:names:tc:opendocument:xmlns:drawing:1.0\" xmlns:fo=\"urn:oasis:names:tc:opendocument:xmlns:xsl-fo-compatible:1.0\" xmlns:xlink=\"http://www.w3.org/1999/xlink\" xmlns:svg=\"urn:oasis:names:tc:opendocument:xmlns:svg-compatible:1.0\" xmlns:dc=\"http://purl.org/dc/elements/1.1/\" xmlns:meta=\"urn:oasis:names:tc:opendocument:xmlns:meta:1.0\"";

struct Writer<'a> {
    doc: &'a Document,
    /// Automatic styles, deduplicated: definition to name.
    auto: HashMap<String, String>,
    defs: String,
    notes: usize,
    tables: usize,
    width: f32,
    rtl: bool,
}

pub fn write(doc: &Document) -> Result<Vec<u8>> {
    let page = doc.meta.page.unwrap_or_default();
    let mut w = Writer { doc, auto: HashMap::new(), defs: String::new(), notes: 0, tables: 0, width: page.content_width(), rtl: doc.rtl() };
    let mut body = String::new();
    w.blocks(&doc.blocks, &mut body, "Text_20_body", 0);
    let decl = "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n";

    let mut pkg = PackageWriter::new();
    pkg.add("mimetype", b"application/vnd.oasis.opendocument.text")?;
    let mut manifest = format!("{decl}<manifest:manifest xmlns:manifest=\"urn:oasis:names:tc:opendocument:xmlns:manifest:1.0\" manifest:version=\"1.2\"><manifest:file-entry manifest:full-path=\"/\" manifest:media-type=\"application/vnd.oasis.opendocument.text\"/>");
    for f in ["content.xml", "styles.xml", "meta.xml"] {
        manifest.push_str(&format!("<manifest:file-entry manifest:full-path=\"{f}\" manifest:media-type=\"text/xml\"/>"));
    }
    for (i, p) in doc.images.iter().enumerate() {
        let name = format!("Pictures/{}.{}", i + 1, p.ext);
        pkg.add(&name, &p.data)?;
        manifest.push_str(&format!("<manifest:file-entry manifest:full-path=\"{name}\" manifest:media-type=\"{}\"/>", p.mime()));
    }
    manifest.push_str("</manifest:manifest>");
    pkg.add("META-INF/manifest.xml", manifest.as_bytes())?;
    pkg.add("meta.xml", format!("{decl}<office:document-meta {NS} office:version=\"1.2\"><office:meta><dc:title>{}</dc:title><meta:initial-creator>{}</meta:initial-creator></office:meta></office:document-meta>",
        escape(&doc.title().unwrap_or_default()), escape(doc.meta.author.as_deref().unwrap_or(""))).as_bytes())?;

    let mut lists = String::new();
    for (name, bullet) in [("LB", true), ("LN", false)] {
        lists.push_str(&format!("<text:list-style style:name=\"{name}\">"));
        for l in 1..=9 {
            let props = format!("<style:list-level-properties text:list-level-position-and-space-mode=\"label-alignment\"><style:list-level-label-alignment text:label-followed-by=\"listtab\" fo:text-indent=\"-0.5cm\" fo:margin-left=\"{}cm\"/></style:list-level-properties>", 0.5 + 0.6 * l as f32);
            if bullet {
                lists.push_str(&format!("<text:list-level-style-bullet text:level=\"{l}\" text:bullet-char=\"{}\">{props}</text:list-level-style-bullet>", ["•", "◦", "▪"][(l - 1) % 3]));
            } else {
                lists.push_str(&format!("<text:list-level-style-number text:level=\"{l}\" style:num-format=\"{}\" style:num-suffix=\".\">{props}</text:list-level-style-number>", "1"));
            }
        }
        lists.push_str("</text:list-style>");
    }
    let fonts = "<office:font-face-decls><style:font-face style:name=\"Mono\" svg:font-family=\"Consolas, Menlo, 'Liberation Mono', monospace\"/></office:font-face-decls>";
    pkg.add("content.xml", format!("{decl}<office:document-content {NS} office:version=\"1.2\">{fonts}<office:automatic-styles>{}{lists}<style:style style:name=\"Brk\" style:family=\"paragraph\" style:parent-style-name=\"Text_20_body\"><style:paragraph-properties fo:break-before=\"page\"/></style:style></office:automatic-styles><office:body><office:text>{body}</office:text></office:body></office:document-content>", w.defs).as_bytes())?;

    let size = doc.meta.size.unwrap_or(11.0);
    let font = escape(doc.meta.font.as_deref().unwrap_or("Calibri"));
    let mode = if w.rtl { " style:writing-mode=\"rl-tb\"" } else { "" };
    let mut st = format!("{decl}<office:document-styles {NS} office:version=\"1.2\">{fonts}<office:styles><style:default-style style:family=\"paragraph\"><style:paragraph-properties{mode}/><style:text-properties fo:font-family=\"{font}\" fo:font-size=\"{size}pt\" fo:language=\"{}\"/></style:default-style><style:style style:name=\"Standard\" style:family=\"paragraph\"/><style:style style:name=\"Text_20_body\" style:display-name=\"Text body\" style:family=\"paragraph\" style:parent-style-name=\"Standard\"><style:paragraph-properties fo:margin-bottom=\"0.25cm\" fo:line-height=\"115%\"/></style:style>", doc.lang());
    for (i, k) in [2.0f32, 1.55, 1.27, 1.1, 1.0, 1.0].iter().enumerate() {
        let n = i + 1;
        st.push_str(&format!("<style:style style:name=\"Heading_20_{n}\" style:display-name=\"Heading {n}\" style:family=\"paragraph\" style:parent-style-name=\"Standard\" style:next-style-name=\"Text_20_body\" style:default-outline-level=\"{n}\"><style:paragraph-properties fo:margin-top=\"0.5cm\" fo:margin-bottom=\"0.2cm\" fo:keep-with-next=\"always\"/><style:text-properties fo:font-weight=\"bold\" fo:font-size=\"{:.1}pt\"/></style:style>", size * k));
    }
    st.push_str(&format!("<style:style style:name=\"Quotations\" style:family=\"paragraph\" style:parent-style-name=\"Text_20_body\"><style:paragraph-properties fo:margin-left=\"0.8cm\" fo:border-left=\"2pt solid #bbbbbb\" fo:padding-left=\"0.3cm\"/><style:text-properties fo:color=\"#555555\"/></style:style><style:style style:name=\"Preformatted_20_Text\" style:display-name=\"Preformatted Text\" style:family=\"paragraph\" style:parent-style-name=\"Standard\"><style:paragraph-properties fo:background-color=\"#f4f4f5\"/><style:text-properties style:font-name=\"Mono\" fo:font-size=\"{:.1}pt\"/></style:style><style:style style:name=\"Horizontal_20_Line\" style:display-name=\"Horizontal Line\" style:family=\"paragraph\" style:parent-style-name=\"Standard\"><style:paragraph-properties fo:margin-bottom=\"0.4cm\" fo:border-bottom=\"0.5pt solid #bbbbbb\"/></style:style></office:styles>", size * 0.86));
    st.push_str(&format!("<office:automatic-styles><style:page-layout style:name=\"pm1\"><style:page-layout-properties fo:page-width=\"{}pt\" fo:page-height=\"{}pt\" fo:margin-top=\"{}pt\" fo:margin-right=\"{}pt\" fo:margin-bottom=\"{}pt\" fo:margin-left=\"{}pt\"{mode}/></style:page-layout></office:automatic-styles><office:master-styles><style:master-page style:name=\"Standard\" style:page-layout-name=\"pm1\"/></office:master-styles></office:document-styles>", page.width, page.height, page.top, page.right, page.bottom, page.left));
    pkg.add("styles.xml", st.as_bytes())?;
    pkg.finish()
}

impl Writer<'_> {
    fn style(&mut self, family: &str, parent: &str, props: String) -> String {
        let key = format!("{family}|{parent}|{props}");
        if let Some(n) = self.auto.get(&key) {
            return n.clone();
        }
        let name = format!("A{}", self.auto.len() + 1);
        let parent = if parent.is_empty() { String::new() } else { format!(" style:parent-style-name=\"{parent}\"") };
        self.defs.push_str(&format!("<style:style style:name=\"{name}\" style:family=\"{family}\"{parent}>{props}</style:style>"));
        self.auto.insert(key, name.clone());
        name
    }

    fn inlines(&mut self, list: &[Inline]) -> String {
        let mut out = String::new();
        for i in list {
            match i {
                Inline::Text { text, style, link } => {
                    let mut p = String::new();
                    if style.bold {
                        p.push_str(" fo:font-weight=\"bold\"");
                    }
                    if style.italic {
                        p.push_str(" fo:font-style=\"italic\"");
                    }
                    if style.underline {
                        p.push_str(" style:text-underline-style=\"solid\"");
                    }
                    if style.strike {
                        p.push_str(" style:text-line-through-style=\"solid\"");
                    }
                    if style.code {
                        p.push_str(" style:font-name=\"Mono\"");
                    }
                    if style.sup || style.sub {
                        p.push_str(&format!(" style:text-position=\"{} 58%\"", if style.sup { "super" } else { "sub" }));
                    }
                    if let Some([r, g, b]) = style.color {
                        p.push_str(&format!(" fo:color=\"#{r:02x}{g:02x}{b:02x}\""));
                    }
                    if let Some([r, g, b]) = style.highlight {
                        p.push_str(&format!(" fo:background-color=\"#{r:02x}{g:02x}{b:02x}\""));
                    }
                    if let Some(s) = style.size {
                        p.push_str(&format!(" fo:font-size=\"{s}pt\""));
                    }
                    let mut s = String::new();
                    let mut spaces = 0;
                    for c in escape(text).chars().chain(['\0']) {
                        if c == ' ' {
                            spaces += 1;
                            continue;
                        }
                        if spaces > 0 {
                            s.push(' ');
                            if spaces > 1 {
                                s.push_str(&format!("<text:s text:c=\"{}\"/>", spaces - 1));
                            }
                            spaces = 0;
                        }
                        match c {
                            '\0' => {}
                            '\u{2003}' => s.push_str("<text:tab/>"),
                            '\n' => s.push_str("<text:line-break/>"),
                            c => s.push(c),
                        }
                    }
                    if !p.is_empty() {
                        let n = self.style("text", "", format!("<style:text-properties{p}/>"));
                        s = format!("<text:span text:style-name=\"{n}\">{s}</text:span>");
                    }
                    if let Some(l) = link.as_deref().filter(|l| safe_link(l)) {
                        s = format!("<text:a xlink:type=\"simple\" xlink:href=\"{}\">{s}</text:a>", escape(l));
                    }
                    out.push_str(&s);
                }
                Inline::Break => out.push_str("<text:line-break/>"),
                Inline::Image(r) => out.push_str(&self.image(r)),
                Inline::Note(n) => {
                    self.notes += 1;
                    let k = self.notes;
                    let b = self.inlines(n);
                    out.push_str(&format!("<text:note text:id=\"n{k}\" text:note-class=\"footnote\"><text:note-citation>{k}</text:note-citation><text:note-body><text:p>{b}</text:p></text:note-body></text:note>"));
                }
                Inline::PageNumber => out.push_str("<text:page-number/>"),
                Inline::PageCount => out.push_str("<text:page-count/>"),
            }
        }
        out
    }

    fn image(&mut self, r: &ImageRef) -> String {
        let p = &self.doc.images[r.id];
        let (nw, nh) = p.points();
        let mut w = r.width.unwrap_or(nw);
        let mut h = r.height.filter(|_| r.width.is_some()).unwrap_or(w * nh / nw);
        if w > self.width {
            h *= self.width / w;
            w = self.width;
        }
        format!("<draw:frame text:anchor-type=\"as-char\" svg:width=\"{w:.1}pt\" svg:height=\"{h:.1}pt\"><draw:image xlink:href=\"Pictures/{}.{}\" xlink:type=\"simple\" xlink:show=\"embed\" xlink:actuate=\"onLoad\"/><svg:desc>{}</svg:desc></draw:frame>", r.id + 1, p.ext, escape(&r.alt))
    }

    fn para_style(&mut self, parent: &str, fmt: &ParaFmt, text: &str) -> String {
        let mut p = String::new();
        let rtl = mostly_rtl(text);
        match fmt.align {
            Align::Center => p.push_str(" fo:text-align=\"center\""),
            Align::Right => p.push_str(" fo:text-align=\"end\""),
            Align::Justify => p.push_str(" fo:text-align=\"justify\""),
            _ => {}
        }
        if let Some(v) = fmt.before {
            p.push_str(&format!(" fo:margin-top=\"{v}pt\""));
        }
        if let Some(v) = fmt.after {
            p.push_str(&format!(" fo:margin-bottom=\"{v}pt\""));
        }
        if fmt.indent.abs() > 0.5 {
            p.push_str(&format!(" fo:margin-left=\"{}pt\"", fmt.indent));
        }
        if fmt.first.abs() > 0.5 {
            p.push_str(&format!(" fo:text-indent=\"{}pt\"", fmt.first));
        }
        if rtl != self.rtl && text.chars().any(char::is_alphabetic) {
            if rtl && !p.contains("text-align") {
                p.push_str(" fo:text-align=\"right\"");
            }
            p.push_str(if rtl { " style:writing-mode=\"rl-tb\"" } else { " style:writing-mode=\"lr-tb\"" });
        }
        if p.is_empty() {
            return parent.to_string();
        }
        self.style("paragraph", parent, format!("<style:paragraph-properties{p}/>"))
    }

    fn blocks(&mut self, list: &[Block], out: &mut String, base: &str, depth: usize) {
        for b in list {
            match b {
                Block::Heading { level, inlines, fmt } => {
                    let l = (*level).clamp(1, 6);
                    let st = self.para_style(&format!("Heading_20_{l}"), fmt, &plain(inlines));
                    let s = self.inlines(inlines);
                    out.push_str(&format!("<text:h text:style-name=\"{st}\" text:outline-level=\"{l}\">{s}</text:h>"));
                }
                Block::Para { inlines, fmt } => {
                    let st = self.para_style(base, fmt, &plain(inlines));
                    let s = self.inlines(inlines);
                    out.push_str(&format!("<text:p text:style-name=\"{st}\">{s}</text:p>"));
                }
                Block::Code { text, .. } => {
                    for l in text.trim_end_matches('\n').split('\n') {
                        let s = self.inlines(&[Inline::text(l.replace('\t', "    "))]);
                        // A leading space would be dropped as ordinary white space.
                        let s = match s.strip_prefix(' ') {
                            Some(rest) => format!("<text:s/>{rest}"),
                            None => s,
                        };
                        out.push_str(&format!("<text:p text:style-name=\"Preformatted_20_Text\">{s}</text:p>"));
                    }
                    out.push_str("<text:p text:style-name=\"Text_20_body\"/>");
                }
                Block::Quote(b) => self.blocks(b, out, "Quotations", depth),
                Block::List { start, items } => {
                    let name = if start.is_some() { "LN" } else { "LB" };
                    out.push_str(&if depth == 0 || start.is_some() {
                        format!("<text:list text:style-name=\"{name}\">")
                    } else {
                        "<text:list text:style-name=\"LB\">".to_string()
                    });
                    for (i, item) in items.iter().enumerate() {
                        match start {
                            Some(s) if i == 0 => out.push_str(&format!("<text:list-item text:start-value=\"{s}\">")),
                            _ => out.push_str("<text:list-item>"),
                        }
                        self.blocks(item, out, "Text_20_body", depth + 1);
                        out.push_str("</text:list-item>");
                    }
                    out.push_str("</text:list>");
                }
                Block::Table(t) => self.table(t, out),
                Block::Image(r) => {
                    let s = self.image(r);
                    out.push_str(&format!("<text:p text:style-name=\"Text_20_body\">{s}</text:p>"));
                }
                Block::Rule => out.push_str("<text:p text:style-name=\"Horizontal_20_Line\"/>"),
                Block::PageBreak => out.push_str("<text:p text:style-name=\"Brk\"/>"),
            }
        }
    }

    fn table(&mut self, t: &Table, out: &mut String) {
        self.tables += 1;
        let cols = t.columns().max(1);
        let total: f32 = t.widths.iter().sum();
        out.push_str(&format!("<table:table table:name=\"Table{}\">", self.tables));
        for i in 0..cols {
            let w = if t.widths.len() == cols && total > 0.0 { t.widths[i] / total } else { 1.0 / cols as f32 } * self.width;
            let st = self.style("table-column", "", format!("<style:table-column-properties style:column-width=\"{w:.1}pt\"/>"));
            out.push_str(&format!("<table:table-column table:style-name=\"{st}\"/>"));
        }
        let mut covered: Vec<u16> = vec![0; cols];
        for (y, row) in t.rows.iter().enumerate() {
            let head = t.header && y == 0;
            if head {
                out.push_str("<table:table-header-rows>");
            }
            out.push_str("<table:table-row>");
            let mut cells = row.iter();
            let mut x = 0;
            while x < cols {
                if covered[x] > 0 {
                    covered[x] -= 1;
                    out.push_str("<table:covered-table-cell/>");
                    x += 1;
                    continue;
                }
                let empty = Cell::new(Vec::new());
                let c = cells.next().unwrap_or(&empty);
                let span = (c.colspan.max(1) as usize).min(cols - x);
                let border = if t.borderless { "none" } else { "0.5pt solid #bfbfbf" };
                let fill = c.fill.or(head.then_some([242, 242, 243])).map(|[r, g, b]| format!(" fo:background-color=\"#{r:02x}{g:02x}{b:02x}\"")).unwrap_or_default();
                let st = self.style("table-cell", "", format!("<style:table-cell-properties fo:border=\"{border}\" fo:padding=\"0.1cm\"{fill}/>"));
                out.push_str(&format!("<table:table-cell table:style-name=\"{st}\" office:value-type=\"string\" table:number-columns-spanned=\"{span}\" table:number-rows-spanned=\"{}\">", c.rowspan.max(1)));
                for b in &c.blocks {
                    match b {
                        Block::Para { inlines, fmt } => {
                            let align = if fmt.align == Align::Auto { c.align } else { fmt.align };
                            let inl = if head { inlines.iter().cloned().map(docx_write::embolden).collect() } else { inlines.clone() };
                            self.blocks(&[Block::Para { inlines: inl, fmt: ParaFmt { align, ..*fmt } }], out, "Standard", 0);
                        }
                        other => self.blocks(std::slice::from_ref(other), out, "Standard", 0),
                    }
                }
                out.push_str("</table:table-cell>");
                for dx in 0..span {
                    covered[x + dx] = c.rowspan.max(1) - 1;
                    if dx > 0 {
                        out.push_str("<table:covered-table-cell/>");
                    }
                }
                x += span;
            }
            out.push_str("</table:table-row>");
            if head {
                out.push_str("</table:table-header-rows>");
            }
        }
        out.push_str("</table:table>");
    }
}
