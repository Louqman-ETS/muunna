//! GitHub flavoured Markdown.

use super::*;
use pulldown_cmark::{CodeBlockKind, Event, HeadingLevel, Options, Parser, Tag, TagEnd};
use std::collections::HashMap;
use std::path::Path;

/// Reads Markdown; local pictures are looked up next to the source file, remote ones are not fetched.
pub fn read(src: &str, base: Option<&Path>) -> Document {
    let opts = Options::ENABLE_TABLES
        | Options::ENABLE_FOOTNOTES
        | Options::ENABLE_STRIKETHROUGH
        | Options::ENABLE_TASKLISTS
        | Options::ENABLE_YAML_STYLE_METADATA_BLOCKS;
    let mut r = Reader { events: Parser::new_ext(src, opts).peekable(), doc: Document::default(), base, notes: HashMap::new() };
    let blocks = r.blocks(None);
    let notes = std::mem::take(&mut r.notes);
    let mut doc = r.doc;
    doc.blocks = blocks;
    if !notes.is_empty() {
        resolve_notes(&mut doc.blocks, &notes);
    }
    doc
}

const NOTE: &str = "note:";

/// Footnotes may be defined after their use, so references are filled in at the end.
fn resolve_notes(blocks: &mut [Block], notes: &HashMap<String, Vec<Inline>>) {
    for b in blocks {
        match b {
            Block::Heading { inlines, .. } | Block::Para { inlines, .. } => {
                for i in inlines {
                    if let Inline::Note(n) = i
                        && let Some(Inline::Text { text, link: Some(l), .. }) = n.first()
                        && &**l == NOTE
                    {
                        *n = notes.get(text).cloned().unwrap_or_default();
                    }
                }
            }
            Block::Quote(b) => resolve_notes(b, notes),
            Block::List { items, .. } => items.iter_mut().for_each(|i| resolve_notes(i, notes)),
            Block::Table(t) => {
                t.rows.iter_mut().flatten().for_each(|c| resolve_notes(&mut c.blocks, notes));
            }
            _ => {}
        }
    }
}

struct Reader<'a> {
    events: std::iter::Peekable<Parser<'a>>,
    doc: Document,
    base: Option<&'a Path>,
    notes: HashMap<String, Vec<Inline>>,
}

impl<'a> Reader<'a> {
    fn blocks(&mut self, end: Option<TagEnd>) -> Vec<Block> {
        let mut out = Vec::new();
        // "Tight" list items hold inline events without a paragraph around them.
        let mut loose: Vec<Inline> = Vec::new();
        macro_rules! flush {
            () => {
                if !loose.is_empty() {
                    out.push(Block::para(std::mem::take(&mut loose)));
                }
            };
        }
        while let Some(ev) = self.events.next() {
            match ev {
                Event::End(t) if Some(t) == end => break,
                Event::End(_) => {}
                Event::Rule => {
                    flush!();
                    out.push(Block::Rule);
                }
                Event::Html(h) => {
                    flush!();
                    let mut html = h.to_string();
                    while let Some(Event::Html(more)) = self.events.peek() {
                        html.push_str(more);
                        self.events.next();
                    }
                    self.html(&html, &mut out);
                }
                Event::Start(tag) => match tag {
                    Tag::Paragraph => {
                        flush!();
                        let i = self.inlines(TagEnd::Paragraph);
                        push_para(&mut out, i);
                    }
                    Tag::Heading { level, .. } => {
                        flush!();
                        let inlines = self.inlines(TagEnd::Heading(level));
                        out.push(Block::Heading { level: level_num(level), inlines, fmt: ParaFmt::default() });
                    }
                    Tag::BlockQuote(k) => {
                        flush!();
                        out.push(Block::Quote(self.blocks(Some(TagEnd::BlockQuote(k)))));
                    }
                    Tag::CodeBlock(kind) => {
                        flush!();
                        let lang = match kind {
                            CodeBlockKind::Fenced(l) => {
                                l.split([' ', ',']).next().filter(|l| !l.is_empty()).map(str::to_string)
                            }
                            CodeBlockKind::Indented => None,
                        };
                        let text = self.raw_text(TagEnd::CodeBlock);
                        out.push(Block::Code { lang, text });
                    }
                    Tag::List(start) => {
                        flush!();
                        let ordered = start.is_some();
                        let mut items = Vec::new();
                        loop {
                            match self.events.next() {
                                Some(Event::Start(Tag::Item)) => items.push(self.blocks(Some(TagEnd::Item))),
                                Some(Event::End(TagEnd::List(o))) if o == ordered => break,
                                None => break,
                                _ => {}
                            }
                        }
                        out.push(Block::List { start, items });
                    }
                    Tag::Table(aligns) => {
                        flush!();
                        out.push(self.table(&aligns));
                    }
                    Tag::FootnoteDefinition(name) => {
                        let body = self.blocks(Some(TagEnd::FootnoteDefinition));
                        let mut inl = Vec::new();
                        for b in body {
                            if let Block::Para { inlines, .. } = b {
                                if !inl.is_empty() {
                                    inl.push(Inline::Break);
                                }
                                inl.extend(inlines);
                            }
                        }
                        self.notes.insert(name.to_string(), inl);
                    }
                    Tag::MetadataBlock(k) => {
                        let text = self.raw_text(TagEnd::MetadataBlock(k));
                        self.front_matter(&text);
                    }
                    Tag::HtmlBlock => {}
                    other => self.inline_event(Event::Start(other), &mut Ctx::default(), &mut loose),
                },
                other => self.inline_event(other, &mut Ctx::default(), &mut loose),
            }
        }
        flush!();
        out
    }

    fn front_matter(&mut self, text: &str) {
        for line in text.lines() {
            if let Some((k, v)) = line.split_once(':') {
                let v = v.trim().trim_matches(['"', '\'']).to_string();
                if v.is_empty() {
                    continue;
                }
                match k.trim() {
                    "title" => self.doc.meta.title = Some(v),
                    "author" => self.doc.meta.author = Some(v),
                    "lang" => self.doc.meta.lang = Some(v),
                    _ => {}
                }
            }
        }
    }

    fn html(&mut self, html: &str, out: &mut Vec<Block>) {
        let sub = html_read::read(html, self.base);
        let offset = self.doc.images.len();
        let mut blocks = sub.blocks;
        shift_images(&mut blocks, offset);
        self.doc.images.extend(sub.images);
        out.extend(blocks);
    }

    fn table(&mut self, aligns: &[pulldown_cmark::Alignment]) -> Block {
        use pulldown_cmark::Alignment as A;
        let mut t = Table { header: true, ..Default::default() };
        let mut row = Vec::new();
        while let Some(ev) = self.events.next() {
            match ev {
                Event::Start(Tag::TableCell) => {
                    let mut cell = Cell::new(vec![Block::para(self.inlines(TagEnd::TableCell))]);
                    cell.align = match aligns.get(row.len()) {
                        Some(A::Center) => Align::Center,
                        Some(A::Right) => Align::Right,
                        Some(A::Left) => Align::Left,
                        _ => Align::Auto,
                    };
                    row.push(cell);
                }
                Event::End(TagEnd::TableHead | TagEnd::TableRow) => t.rows.push(std::mem::take(&mut row)),
                Event::End(TagEnd::Table) => break,
                _ => {}
            }
        }
        Block::Table(t)
    }

    fn raw_text(&mut self, end: TagEnd) -> String {
        let mut s = String::new();
        for ev in self.events.by_ref() {
            match ev {
                Event::Text(t) | Event::Html(t) | Event::Code(t) => s.push_str(&t),
                Event::End(e) if e == end => break,
                _ => {}
            }
        }
        s
    }

    fn inlines(&mut self, end: TagEnd) -> Vec<Inline> {
        let mut out = Vec::new();
        let mut ctx = Ctx::default();
        while let Some(ev) = self.events.next() {
            if matches!(&ev, Event::End(e) if *e == end) {
                break;
            }
            self.inline_event(ev, &mut ctx, &mut out);
        }
        out
    }

    fn inline_event(&mut self, ev: Event<'a>, ctx: &mut Ctx, out: &mut Vec<Inline>) {
        match ev {
            Event::Text(t) => push_text(out, &t, &ctx.style, &ctx.link),
            Event::Code(t) => {
                let style = Style { code: true, ..ctx.style.clone() };
                push_text(out, &t, &style, &ctx.link);
            }
            Event::SoftBreak => push_text(out, " ", &ctx.style, &ctx.link),
            Event::HardBreak => out.push(Inline::Break),
            Event::TaskListMarker(done) => push_text(out, if done { "☑ " } else { "☐ " }, &ctx.style, &None),
            Event::InlineHtml(h) => {
                let tag = h.trim_matches(['<', '>', ' ']).to_ascii_lowercase();
                match tag.as_str() {
                    "br" | "br/" | "br /" => out.push(Inline::Break),
                    "u" | "/u" | "ins" | "/ins" => ctx.style.underline = !tag.starts_with('/'),
                    "b" | "/b" | "strong" | "/strong" => ctx.style.bold = !tag.starts_with('/'),
                    "i" | "/i" | "em" | "/em" => ctx.style.italic = !tag.starts_with('/'),
                    "sup" | "/sup" => ctx.style.sup = !tag.starts_with('/'),
                    "sub" | "/sub" => ctx.style.sub = !tag.starts_with('/'),
                    "code" | "/code" | "kbd" | "/kbd" => ctx.style.code = !tag.starts_with('/'),
                    t if t.starts_with("img ") => {
                        let mut blocks = Vec::new();
                        self.html(&h, &mut blocks);
                        for b in blocks {
                            if let Block::Image(r) = b {
                                out.push(Inline::Image(r));
                            }
                        }
                    }
                    _ => {}
                }
            }
            Event::FootnoteReference(name) => {
                let mark = Inline::Text { text: name.to_string(), style: Style::default(), link: Some(NOTE.into()) };
                out.push(Inline::Note(vec![mark]));
            }
            Event::Start(tag) => match tag {
                Tag::Emphasis => ctx.nest(|s| s.italic = true),
                Tag::Strong => ctx.nest(|s| s.bold = true),
                Tag::Strikethrough => ctx.nest(|s| s.strike = true),
                Tag::Link { dest_url, .. } => ctx.link = Some(Arc::from(&*dest_url)),
                Tag::Image { dest_url, .. } => {
                    let alt = self.raw_text(TagEnd::Image);
                    match load_local(&dest_url, self.base).and_then(|d| self.doc.add_image(d)) {
                        Some(id) => out.push(Inline::Image(ImageRef { id, width: None, height: None, alt })),
                        None => {
                            let label = if alt.is_empty() { dest_url.to_string() } else { alt };
                            push_text(out, &label, &ctx.style, &Some(Arc::from(&*dest_url)));
                        }
                    }
                }
                _ => {}
            },
            Event::End(tag) => match tag {
                TagEnd::Emphasis | TagEnd::Strong | TagEnd::Strikethrough => ctx.unnest(),
                TagEnd::Link => ctx.link = None,
                _ => {}
            },
            _ => {}
        }
    }
}

#[derive(Default)]
struct Ctx {
    style: Style,
    stack: Vec<Style>,
    link: Option<Arc<str>>,
}

impl Ctx {
    fn nest(&mut self, f: impl FnOnce(&mut Style)) {
        self.stack.push(self.style.clone());
        f(&mut self.style);
    }
    fn unnest(&mut self) {
        self.style = self.stack.pop().unwrap_or_default();
    }
}

/// A paragraph made of one picture becomes a block picture.
pub(super) fn push_para(out: &mut Vec<Block>, mut inlines: Vec<Inline>) {
    if inlines.len() == 1 && matches!(inlines[0], Inline::Image(_)) {
        if let Some(Inline::Image(r)) = inlines.pop() {
            out.push(Block::Image(r));
        }
    } else if !inlines.is_empty() {
        out.push(Block::para(inlines));
    }
}

/// Loads a `data:` picture or one stored near the source file. Nothing is ever downloaded.
pub(super) fn load_local(url: &str, base: Option<&Path>) -> Option<Vec<u8>> {
    if let Some(data) = url.strip_prefix("data:") {
        let (head, body) = data.split_once(',')?;
        return if head.ends_with(";base64") { html_read::base64_decode(body) } else { None };
    }
    if url.contains("://") || url.starts_with("//") {
        return None;
    }
    let clean = url.split(['?', '#']).next()?;
    let path = base?.parent()?.join(percent_decode(clean));
    if std::fs::metadata(&path).ok()?.len() > crate::MAX_ENTRY {
        return None;
    }
    std::fs::read(path).ok()
}

pub(super) fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%'
            && let Some(v) = b.get(i + 1..i + 3).and_then(|h| std::str::from_utf8(h).ok()).and_then(|h| u8::from_str_radix(h, 16).ok())
        {
            out.push(v);
            i += 3;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn level_num(l: HeadingLevel) -> u8 {
    l as u8
}

// ---------------------------------------------------------------- writer

/// Writes Markdown. Pictures are referenced as `<folder>/image-N.ext`; the caller stores them.
pub fn write(doc: &Document, folder: &str) -> String {
    use percent_encoding::{AsciiSet, NON_ALPHANUMERIC, utf8_percent_encode};
    const ESCAPE: &AsciiSet = &NON_ALPHANUMERIC.remove(b'-').remove(b'_').remove(b'.').remove(b'~').remove(b'/');
    let folder = utf8_percent_encode(folder, ESCAPE).to_string();
    let mut w = Writer { doc, folder: &folder, notes: Vec::new() };
    let mut out = String::new();
    if let Some(t) = &doc.meta.title {
        let first = doc.title().unwrap_or_default();
        let has = doc.blocks.iter().any(|b| matches!(b, Block::Heading { level: 1, .. }));
        if !has && first == *t && !t.trim().is_empty() {
            out.push_str(&format!("# {}\n\n", escape(t)));
        }
    }
    w.blocks(&doc.blocks, &mut out, false);
    for (i, n) in std::mem::take(&mut w.notes).iter().enumerate() {
        out.push_str(&format!("[^{}]: {}\n", i + 1, n));
    }
    let mut s = out.trim_end().to_string();
    s.push('\n');
    s
}

struct Writer<'a> {
    doc: &'a Document,
    folder: &'a str,
    notes: Vec<String>,
}

fn escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 8);
    let mut prev = ' ';
    let mut it = s.chars().peekable();
    while let Some(c) = it.next() {
        let next = it.peek().copied().unwrap_or(' ');
        let special = match c {
            '\\' | '`' | '*' | '[' | ']' | '<' | '|' => true,
            // Only an underscore at a word edge would start emphasis.
            '_' => !(prev.is_alphanumeric() && next.is_alphanumeric()),
            _ => false,
        };
        if special {
            out.push('\\');
        }
        out.push(c);
        prev = c;
    }
    out
}

/// Protects a line that would otherwise start a list, heading or quote.
fn escape_line_start(s: String) -> String {
    let t = s.trim_start();
    let digits = t.chars().take_while(char::is_ascii_digit).count();
    let risky = t.starts_with(['#', '>'])
        || ["- ", "+ ", "---", "==="].iter().any(|p| t.starts_with(p))
        || (digits > 0 && (t[digits..].starts_with(". ") || t[digits..].starts_with(") ")));
    if !risky {
        return s;
    }
    if digits > 0 { format!("{}\\{}", &t[..digits], &t[digits..]) } else { format!("\\{t}") }
}

impl Writer<'_> {
    fn image(&self, r: &ImageRef) -> String {
        let p = &self.doc.images[r.id];
        let alt = escape(&r.alt.replace('\n', " "));
        format!("![{alt}]({}/image-{}.{})", self.folder, r.id + 1, p.ext)
    }

    fn inlines(&mut self, list: &[Inline], heading: bool) -> String {
        let mut out = String::new();
        let mut bold_end = None;
        for i in list {
            match i {
                Inline::Text { text, style, link } => {
                    let text = text.replace('\u{a0}', " ");
                    // Markers must hug the words, so outer spaces stay outside.
                    let core = text.trim();
                    if core.is_empty() {
                        out.push_str(&text);
                        continue;
                    }
                    let lead = &text[..text.len() - text.trim_start().len()];
                    let trail = &text[text.trim_end().len()..];
                    let mut s = if style.code {
                        let fence = if core.contains('`') { "``" } else { "`" };
                        format!("{fence}{core}{fence}")
                    } else {
                        escape(core)
                    };
                    if style.strike {
                        s = format!("~~{s}~~");
                    }
                    match (style.bold && !heading, style.italic) {
                        (true, true) => s = format!("***{s}***"),
                        (true, false) => s = format!("**{s}**"),
                        (false, true) => s = format!("*{s}*"),
                        _ => {}
                    }
                    if style.sup {
                        s = format!("<sup>{s}</sup>");
                    } else if style.sub {
                        s = format!("<sub>{s}</sub>");
                    }
                    if let Some(l) = link {
                        s = format!("[{s}]({})", l.replace(' ', "%20").replace(')', "%29"));
                    }
                    out.push_str(lead);
                    // Two bold runs side by side would read as literal asterisks.
                    if let Some(rest) = s.strip_prefix("**") && bold_end == Some(out.len()) {
                        out.truncate(out.len() - 2);
                        out.push_str(rest);
                    } else {
                        out.push_str(&s);
                    }
                    bold_end = s.starts_with("**").then_some(out.len());
                    out.push_str(trail);
                }
                Inline::Break => out.push_str(if heading { " " } else { "\\\n" }),
                Inline::Image(r) => out.push_str(&self.image(r)),
                Inline::Note(n) => {
                    let body = self.inlines(n, true);
                    self.notes.push(body);
                    out.push_str(&format!("[^{}]", self.notes.len()));
                }
                Inline::PageNumber | Inline::PageCount => {}
            }
        }
        out
    }

    fn blocks(&mut self, list: &[Block], out: &mut String, tight: bool) {
        let sep = if tight { "\n" } else { "\n\n" };
        let mut prev_list = None;
        for b in list {
            let is_list = if let Block::List { start, .. } = b { Some(start.is_some()) } else { None };
            // Two lists of the same kind in a row would merge.
            if is_list.is_some() && prev_list == is_list {
                out.push_str("<!-- -->\n\n");
            }
            prev_list = is_list;
            match b {
                Block::Heading { level, inlines, .. } => {
                    let s = self.inlines(inlines, true);
                    if !s.trim().is_empty() {
                        out.push_str(&format!("{} {}{sep}", "#".repeat((*level).clamp(1, 6) as usize), s.trim()));
                    }
                }
                Block::Para { inlines, .. } => {
                    let end = inlines.iter().rposition(|i| match i {
                        Inline::Break | Inline::PageNumber | Inline::PageCount => false,
                        Inline::Text { text, .. } => !text.trim().is_empty(),
                        _ => true,
                    });
                    let Some(end) = end else { continue };
                    let s = self.inlines(&inlines[..=end], false);
                    let s = s.trim();
                    if !s.is_empty() {
                        out.push_str(&escape_line_start(s.to_string()));
                        out.push_str(sep);
                    }
                }
                Block::Code { lang, text } => {
                    let fence = if text.contains("```") { "````" } else { "```" };
                    let lang = lang.as_deref().unwrap_or("");
                    out.push_str(&format!("{fence}{lang}\n{}\n{fence}{sep}", text.trim_end_matches('\n')));
                }
                Block::Quote(b) => {
                    let mut s = String::new();
                    self.blocks(b, &mut s, false);
                    for l in s.trim_end().split('\n') {
                        out.push_str(if l.is_empty() { ">" } else { "> " });
                        out.push_str(l);
                        out.push('\n');
                    }
                    out.push('\n');
                }
                Block::List { start, items } => {
                    for (i, item) in items.iter().enumerate() {
                        let mark = match start {
                            Some(s) => format!("{}. ", s + i as u64),
                            None => "- ".into(),
                        };
                        let mut s = String::new();
                        self.blocks(item, &mut s, item.iter().filter(|b| !matches!(b, Block::List { .. })).count() <= 1);
                        let pad = " ".repeat(mark.len());
                        for (j, l) in s.trim_end().split('\n').enumerate() {
                            if j == 0 {
                                out.push_str(&mark);
                            } else if !l.is_empty() {
                                out.push_str(&pad);
                            }
                            out.push_str(l);
                            out.push('\n');
                        }
                    }
                    out.push('\n');
                }
                Block::Table(t) => self.table(t, out),
                Block::Image(r) => {
                    out.push_str(&self.image(r));
                    out.push_str(sep);
                }
                Block::Rule => out.push_str("---\n\n"),
                Block::PageBreak => {}
            }
        }
    }

    fn table(&mut self, t: &Table, out: &mut String) {
        let cols = t.columns();
        if cols == 0 {
            return;
        }
        // Spans have no Markdown equivalent: fall back to the expanded grid for them.
        let simple = t.rows.iter().flatten().all(|c| c.colspan <= 1 && c.rowspan <= 1);
        let rows: Vec<Vec<String>> = if simple {
            t.rows
                .iter()
                .enumerate()
                .map(|(y, r)| {
                    r.iter()
                        .map(|c| {
                            let parts: Vec<String> = c
                                .blocks
                                .iter()
                                .map(|b| match b {
                                    Block::Para { inlines, .. } | Block::Heading { inlines, .. } => {
                                        self.inlines(inlines, y == 0).replace("\\\n", "<br>")
                                    }
                                    Block::Image(r) => self.image(r),
                                    other => escape(&plain_blocks(std::slice::from_ref(other))),
                                })
                                .collect();
                            parts.join("<br>").replace('\n', "<br>")
                        })
                        .collect()
                })
                .collect()
        } else {
            t.grid().iter().map(|r| r.iter().map(|s| escape(s).replace('\n', "<br>")).collect()).collect()
        };
        for (i, row) in rows.iter().enumerate() {
            out.push('|');
            for c in 0..cols {
                out.push_str(&format!(" {} |", row.get(c).map_or("", |s| s.trim())));
            }
            out.push('\n');
            if i == 0 {
                out.push('|');
                for c in 0..cols {
                    let a = t.rows.get(1).unwrap_or(&t.rows[0]).get(c).map(Cell::alignment).unwrap_or_default();
                    out.push_str(match a {
                        Align::Center => " :---: |",
                        Align::Right => " ---: |",
                        _ => " --- |",
                    });
                }
                out.push('\n');
            }
        }
        out.push('\n');
    }
}
