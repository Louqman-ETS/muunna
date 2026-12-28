//! HTML, parsed the way browsers do. Scripts are ignored and nothing is fetched from the network.

use super::*;
use html5ever::tendril::TendrilSink;
use markup5ever_rcdom::{Handle, NodeData, RcDom};
use std::path::Path;

/// Finds a picture referenced by the page (used by EPUB, whose pictures live in the archive).
pub type Loader<'a> = &'a mut dyn FnMut(&str) -> Option<Vec<u8>>;

pub fn read(html: &str, base: Option<&Path>) -> Document {
    read_with(html, &mut |src| markdown::load_local(src, base))
}

pub fn read_with(html: &str, loader: Loader) -> Document {
    let dom = html5ever::parse_document(RcDom::default(), Default::default()).one(html);
    let mut r = Reader { doc: Document::default(), loader, depth: 0 };
    let mut out = Sink::default();
    r.walk(&dom.document, &Ctx::default(), &mut out);
    let blocks = out.finish();
    let mut doc = r.doc;
    doc.blocks = blocks;
    doc
}

#[derive(Clone, Default)]
struct Ctx {
    style: Style,
    link: Option<Arc<str>>,
    align: Align,
}

#[derive(Default)]
struct Sink {
    blocks: Vec<Block>,
    line: Vec<Inline>,
    align: Align,
}

impl Sink {
    fn flush(&mut self) {
        let mut line = std::mem::take(&mut self.line);
        trim(&mut line);
        if line.is_empty() {
            return;
        }
        if line.iter().all(|i| matches!(i, Inline::Image(_))) {
            for i in line {
                if let Inline::Image(r) = i {
                    self.blocks.push(Block::Image(r));
                }
            }
            return;
        }
        let fmt = ParaFmt { align: self.align, ..Default::default() };
        self.blocks.push(Block::Para { inlines: line, fmt });
    }

    fn finish(mut self) -> Vec<Block> {
        self.flush();
        self.blocks
    }

    fn ends_with_space(&self) -> bool {
        match self.line.last() {
            Some(Inline::Text { text, .. }) => text.ends_with(char::is_whitespace),
            Some(Inline::Break) | None => true,
            _ => false,
        }
    }
}

/// Drops collapsible white space at both ends of a paragraph.
fn trim(line: &mut Vec<Inline>) {
    while let Some(first) = line.first_mut() {
        match first {
            Inline::Text { text, .. } => {
                let t = text.trim_start_matches([' ', '\n', '\t']).to_string();
                if t.is_empty() {
                    line.remove(0);
                    continue;
                }
                *text = t;
                break;
            }
            Inline::Break => {
                line.remove(0);
            }
            _ => break,
        }
    }
    while let Some(last) = line.last_mut() {
        match last {
            Inline::Text { text, .. } => {
                let t = text.trim_end_matches([' ', '\n', '\t']).to_string();
                if t.is_empty() {
                    line.pop();
                    continue;
                }
                *text = t;
                break;
            }
            Inline::Break => {
                line.pop();
            }
            _ => break,
        }
    }
}

struct Reader<'l> {
    doc: Document,
    loader: Loader<'l>,
    depth: usize,
}

fn attr(node: &Handle, name: &str) -> Option<String> {
    match &node.data {
        NodeData::Element { attrs, .. } => {
            attrs.borrow().iter().find(|a| &*a.name.local == name).map(|a| a.value.to_string())
        }
        _ => None,
    }
}

fn tag(node: &Handle) -> Option<&str> {
    match &node.data {
        NodeData::Element { name, .. } => Some(&name.local),
        _ => None,
    }
}

fn text_of(node: &Handle, out: &mut String) {
    if let NodeData::Text { contents } = &node.data {
        out.push_str(&contents.borrow());
    }
    if tag(node) == Some("br") {
        out.push('\n');
    }
    for c in node.children.borrow().iter() {
        text_of(c, out);
    }
}

fn css_len(v: &str) -> Option<f32> {
    let v = v.trim();
    let end = v.find(|c: char| !(c.is_ascii_digit() || c == '.')).unwrap_or(v.len());
    let n: f32 = v[..end].parse().ok()?;
    match v[end..].trim() {
        "px" | "" => Some(n * 0.75),
        "pt" => Some(n),
        "in" => Some(n * 72.0),
        "cm" => Some(n * 28.35),
        "mm" => Some(n * 2.835),
        _ => None,
    }
}

fn apply_css(css: &str, ctx: &mut Ctx) -> bool {
    let mut hidden = false;
    for decl in css.split(';') {
        let Some((k, v)) = decl.split_once(':') else { continue };
        let v = v.trim().trim_end_matches("!important").trim();
        match k.trim().to_ascii_lowercase().as_str() {
            "color" => ctx.style.color = parse_color(v).or(ctx.style.color),
            "background-color" | "background" => ctx.style.highlight = parse_color(v).or(ctx.style.highlight),
            "font-weight" => ctx.style.bold = matches!(v, "bold" | "bolder" | "600" | "700" | "800" | "900"),
            "font-style" => ctx.style.italic = v == "italic" || v == "oblique",
            "font-size" => ctx.style.size = css_len(v).filter(|s| (4.0..200.0).contains(s)).or(ctx.style.size),
            "text-decoration" | "text-decoration-line" => {
                ctx.style.underline |= v.contains("underline");
                ctx.style.strike |= v.contains("line-through");
            }
            "text-align" => {
                ctx.align = match v {
                    "center" => Align::Center,
                    "right" | "end" => Align::Right,
                    "justify" => Align::Justify,
                    "left" => Align::Left,
                    _ => ctx.align,
                }
            }
            "display" => hidden |= v == "none",
            _ => {}
        }
    }
    hidden
}

impl Reader<'_> {
    fn children(&mut self, node: &Handle, ctx: &Ctx, out: &mut Sink) {
        for c in node.children.borrow().iter() {
            self.walk(c, ctx, out);
        }
    }

    /// Content of a container that owns its blocks (quote, list item, table cell).
    fn nested(&mut self, node: &Handle, ctx: &Ctx) -> Vec<Block> {
        let mut s = Sink { align: ctx.align, ..Default::default() };
        self.children(node, ctx, &mut s);
        s.finish()
    }

    fn walk(&mut self, node: &Handle, ctx: &Ctx, out: &mut Sink) {
        // Hostile pages nest thousands of elements to exhaust the stack.
        if self.depth > 400 {
            return;
        }
        self.depth += 1;
        self.walk_inner(node, ctx, out);
        self.depth -= 1;
    }

    fn walk_inner(&mut self, node: &Handle, ctx: &Ctx, out: &mut Sink) {
        match &node.data {
            NodeData::Text { contents } => {
                let raw = contents.borrow();
                let mut s = String::with_capacity(raw.len());
                let mut space = out.ends_with_space();
                for c in raw.chars() {
                    if matches!(c, ' ' | '\n' | '\t' | '\r' | '\u{c}') {
                        if !space {
                            s.push(' ');
                        }
                        space = true;
                    } else {
                        s.push(c);
                        space = false;
                    }
                }
                push_text(&mut out.line, &s, &ctx.style, &ctx.link);
            }
            NodeData::Element { .. } => self.element(node, ctx, out),
            _ => self.children(node, ctx, out),
        }
    }

    fn element(&mut self, node: &Handle, ctx: &Ctx, out: &mut Sink) {
        let Some(name) = tag(node).map(str::to_string) else { return };
        let mut c = ctx.clone();
        if attr(node, "hidden").is_some() {
            return;
        }
        if let Some(css) = attr(node, "style")
            && apply_css(&css, &mut c)
        {
            return;
        }
        match name.as_str() {
            "script" | "style" | "noscript" | "template" | "iframe" | "object" | "video" | "audio" | "canvas"
            | "select" | "button" | "input" | "textarea" => {}
            "html" => {
                self.doc.meta.lang = attr(node, "lang").or_else(|| attr(node, "xml:lang")).filter(|l| !l.is_empty());
                self.children(node, &c, out);
            }
            "head" => {
                for ch in node.children.borrow().iter() {
                    match tag(ch) {
                        Some("title") => {
                            let mut s = String::new();
                            text_of(ch, &mut s);
                            self.doc.meta.title = Some(s.split_whitespace().collect::<Vec<_>>().join(" "));
                        }
                        Some("meta") if attr(ch, "name").as_deref() == Some("author") => {
                            self.doc.meta.author = attr(ch, "content");
                        }
                        _ => {}
                    }
                }
            }
            "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => {
                out.flush();
                let mut s = Sink::default();
                self.children(node, &c, &mut s);
                s.flush();
                let level = name.as_bytes()[1] - b'0';
                for b in s.blocks {
                    match b {
                        Block::Para { inlines, .. } => {
                            let fmt = ParaFmt { align: c.align, ..Default::default() };
                            out.blocks.push(Block::Heading { level, inlines, fmt });
                        }
                        other => out.blocks.push(other),
                    }
                }
            }
            "br" => out.line.push(Inline::Break),
            "hr" => {
                out.flush();
                out.blocks.push(Block::Rule);
            }
            "img" | "image" => {
                let src = attr(node, "src").or_else(|| attr(node, "href")).unwrap_or_default();
                let alt = attr(node, "alt").unwrap_or_default();
                match (self.loader)(&src).and_then(|d| self.doc.add_image(d)) {
                    Some(id) => {
                        let dim = |n: &str| attr(node, n).and_then(|v| css_len(&v));
                        out.line.push(Inline::Image(ImageRef { id, width: dim("width"), height: dim("height"), alt }));
                    }
                    None => push_text(&mut out.line, &alt, &c.style, &c.link),
                }
            }
            "svg" => {
                let bytes = serialize_svg(node);
                if let Some(id) = self.doc.add_image(bytes.into_bytes()) {
                    out.line.push(Inline::Image(ImageRef { id, width: None, height: None, alt: String::new() }));
                }
            }
            "pre" => {
                out.flush();
                let mut text = String::new();
                text_of(node, &mut text);
                let lang = node
                    .children
                    .borrow()
                    .iter()
                    .chain(std::iter::once(node))
                    .filter_map(|n| attr(n, "class"))
                    .find_map(|cl| {
                        cl.split_whitespace().find_map(|c| c.strip_prefix("language-").map(str::to_string))
                    });
                out.blocks.push(Block::Code { lang, text: text.trim_matches('\n').to_string() });
            }
            "blockquote" => {
                out.flush();
                let b = self.nested(node, &c);
                out.blocks.push(Block::Quote(b));
            }
            "ul" | "ol" | "menu" => {
                out.flush();
                let start = (name == "ol").then(|| attr(node, "start").and_then(|s| s.parse().ok()).unwrap_or(1));
                let mut items: Vec<Vec<Block>> = Vec::new();
                for ch in node.children.borrow().iter() {
                    match tag(ch) {
                        Some("li") => items.push(self.nested(ch, &c)),
                        // A list placed directly in a list belongs to the item before it.
                        Some("ul" | "ol") => {
                            let mut s = Sink::default();
                            self.walk(ch, &c, &mut s);
                            match items.last_mut() {
                                Some(l) => l.extend(s.finish()),
                                None => items.push(s.finish()),
                            }
                        }
                        _ => {}
                    }
                }
                if !items.is_empty() {
                    out.blocks.push(Block::List { start, items });
                }
            }
            "table" => {
                out.flush();
                let mut t = Table::default();
                self.rows(node, &c, &mut t, false, &mut out.blocks);
                if t.columns() == 1 && t.rows.len() == 1 {
                    // Single cell tables only exist for positioning.
                    out.blocks.extend(t.rows.remove(0).remove(0).blocks);
                } else if !t.rows.is_empty() {
                    out.blocks.push(Block::Table(t));
                }
            }
            "dt" => {
                out.flush();
                c.style.bold = true;
                self.children(node, &c, out);
                out.flush();
            }
            "dd" => {
                out.flush();
                let b = self.nested(node, &c);
                for mut b in b {
                    if let Block::Para { fmt, .. } = &mut b {
                        fmt.indent = 24.0;
                    }
                    out.blocks.push(b);
                }
            }
            "p" | "div" | "section" | "article" | "header" | "footer" | "main" | "nav" | "aside" | "figure"
            | "figcaption" | "address" | "details" | "summary" | "fieldset" | "form" | "body" | "center" | "dl"
            | "hgroup" => {
                out.flush();
                if name == "center" {
                    c.align = Align::Center;
                }
                let before = std::mem::replace(&mut out.align, c.align);
                self.children(node, &c, out);
                out.flush();
                out.align = before;
            }
            _ => {
                match name.as_str() {
                    "b" | "strong" => c.style.bold = true,
                    "i" | "em" | "cite" | "var" | "dfn" => c.style.italic = true,
                    "u" | "ins" => c.style.underline = true,
                    "s" | "del" | "strike" => c.style.strike = true,
                    "code" | "kbd" | "samp" | "tt" => c.style.code = true,
                    "sup" => c.style.sup = true,
                    "sub" => c.style.sub = true,
                    "mark" => c.style.highlight = Some([255, 240, 130]),
                    "font" => c.style.color = attr(node, "color").and_then(|v| parse_color(&v)).or(c.style.color),
                    "a" => {
                        // In-page anchors have no target once converted.
                        c.link = attr(node, "href")
                            .filter(|h| h.contains("://") || h.starts_with("mailto:") || h.starts_with("tel:"))
                            .map(Arc::from)
                            .or(c.link);
                    }
                    _ => {}
                }
                self.children(node, &c, out);
            }
        }
    }

    fn rows(&mut self, node: &Handle, ctx: &Ctx, t: &mut Table, head: bool, before: &mut Vec<Block>) {
        for ch in node.children.borrow().iter() {
            match tag(ch) {
                Some("thead") => self.rows(ch, ctx, t, true, before),
                Some("tbody" | "tfoot") => self.rows(ch, ctx, t, false, before),
                Some("caption") => before.extend(self.nested(ch, ctx)),
                Some("tr") => {
                    let mut row = Vec::new();
                    let mut all_head = true;
                    for cell in ch.children.borrow().iter() {
                        let Some(kind @ ("td" | "th")) = tag(cell) else { continue };
                        all_head &= kind == "th";
                        let mut c = ctx.clone();
                        c.align = match attr(cell, "align").as_deref() {
                            Some("center") => Align::Center,
                            Some("right") => Align::Right,
                            _ => Align::Auto,
                        };
                        let mut fill = attr(cell, "bgcolor").and_then(|v| parse_color(&v));
                        if let Some(css) = attr(cell, "style") {
                            apply_css(&css, &mut c);
                            fill = c.style.highlight.take().or(fill);
                        }
                        let span = |n: &str| attr(cell, n).and_then(|v| v.trim().parse().ok()).unwrap_or(1).clamp(1, 1000);
                        let align = c.align;
                        c.align = Align::Auto;
                        row.push(Cell {
                            blocks: self.nested(cell, &c),
                            colspan: span("colspan"),
                            rowspan: span("rowspan"),
                            fill,
                            align,
                        });
                    }
                    if !row.is_empty() {
                        if t.rows.is_empty() && (head || all_head) {
                            t.header = true;
                        }
                        t.rows.push(row);
                    }
                }
                _ => {}
            }
        }
    }
}

fn serialize_svg(node: &Handle) -> String {
    fn go(node: &Handle, out: &mut String, root: bool) {
        match &node.data {
            NodeData::Text { contents } => out.push_str(&xml::escape(&contents.borrow())),
            NodeData::Element { name, attrs, .. } => {
                out.push('<');
                out.push_str(&name.local);
                if root {
                    out.push_str(" xmlns=\"http://www.w3.org/2000/svg\" xmlns:xlink=\"http://www.w3.org/1999/xlink\"");
                }
                for a in attrs.borrow().iter().filter(|a| !a.name.local.starts_with("xmlns")) {
                    let p = if &*a.name.local == "href" && a.name.prefix.is_some() { "xlink:" } else { "" };
                    out.push_str(&format!(" {p}{}=\"{}\"", a.name.local, xml::escape(&a.value)));
                }
                out.push('>');
                for c in node.children.borrow().iter() {
                    go(c, out, false);
                }
                out.push_str(&format!("</{}>", name.local));
            }
            _ => {}
        }
    }
    let mut s = String::new();
    go(node, &mut s, true);
    s
}

pub fn base64_decode(s: &str) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(s.len() * 3 / 4);
    let (mut acc, mut bits) = (0u32, 0);
    for b in s.bytes() {
        let v = match b {
            b'A'..=b'Z' => b - b'A',
            b'a'..=b'z' => b - b'a' + 26,
            b'0'..=b'9' => b - b'0' + 52,
            b'+' | b'-' => 62,
            b'/' | b'_' => 63,
            b'=' => break,
            b' ' | b'\n' | b'\r' | b'\t' => continue,
            _ => return None,
        };
        acc = (acc << 6) | v as u32;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
        }
    }
    Some(out)
}

pub fn base64_encode(data: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for c in data.chunks(3) {
        let n = (c[0] as u32) << 16 | (*c.get(1).unwrap_or(&0) as u32) << 8 | *c.get(2).unwrap_or(&0) as u32;
        for i in 0..4 {
            out.push(if i <= c.len() { T[(n >> (18 - 6 * i)) as usize & 63] as char } else { '=' });
        }
    }
    out
}
