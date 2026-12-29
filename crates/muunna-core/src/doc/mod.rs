//! The document model shared by all readers and writers.

use std::sync::Arc;

pub mod docx_read;
pub mod docx_write;
pub mod epub;
pub mod html_read;
pub mod html_write;
pub mod markdown;
pub mod odt;
pub mod pdf_write;
pub mod pptx_read;
pub mod rtf;
pub mod text;
pub mod xml;

#[derive(Clone, Debug, Default)]
pub struct Document {
    pub meta: Meta,
    pub blocks: Vec<Block>,
    pub images: Vec<Picture>,
    /// What the reader could not bring here.
    pub lost: crate::Lost,
}

#[derive(Clone, Debug, Default)]
pub struct Meta {
    pub title: Option<String>,
    pub author: Option<String>,
    pub lang: Option<String>,
    pub page: Option<Page>,
    /// Default font family and size, in points, when the source states them.
    pub font: Option<String>,
    pub size: Option<f32>,
    pub header: Vec<Block>,
    pub footer: Vec<Block>,
}

/// Page geometry in points.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Page {
    pub width: f32,
    pub height: f32,
    pub top: f32,
    pub right: f32,
    pub bottom: f32,
    pub left: f32,
}

impl Default for Page {
    fn default() -> Self {
        Page { width: 595.3, height: 841.9, top: 62.0, right: 62.0, bottom: 62.0, left: 62.0 }
    }
}

impl Page {
    pub fn content_width(&self) -> f32 {
        (self.width - self.left - self.right).max(36.0)
    }
}

/// An image embedded in a document, always in a web-safe format (PNG, JPEG, GIF, WebP or SVG).
#[derive(Clone, Debug)]
pub struct Picture {
    pub data: Arc<Vec<u8>>,
    pub ext: &'static str,
    /// Pixel size.
    pub width: u32,
    pub height: u32,
}

impl Picture {
    /// Accepts any image the engine can read, re-encoding the formats that documents cannot hold.
    pub fn load(data: Vec<u8>) -> Option<Picture> {
        use image::ImageFormat as F;
        if let Ok(fmt) = image::guess_format(&data) {
            let ext = match fmt {
                F::Png => "png",
                F::Jpeg => "jpg",
                F::Gif => "gif",
                _ => {
                    let img = image::load_from_memory_with_format(&data, fmt).ok()?;
                    let mut out = std::io::Cursor::new(Vec::new());
                    img.write_to(&mut out, F::Png).ok()?;
                    return Some(Picture {
                        width: img.width(),
                        height: img.height(),
                        data: Arc::new(out.into_inner()),
                        ext: "png",
                    });
                }
            };
            let reader = image::ImageReader::with_format(std::io::Cursor::new(&data), fmt);
            let (width, height) = reader.into_dimensions().ok()?;
            return Some(Picture { data: Arc::new(data), ext, width, height });
        }
        // SVG is rasterised at twice its size: Word and most readers handle PNG more reliably.
        let img = crate::image_conv::render_svg(&data, 2.0).ok()?;
        let mut out = std::io::Cursor::new(Vec::new());
        img.write_to(&mut out, F::Png).ok()?;
        Some(Picture {
            width: img.width() / 2,
            height: img.height() / 2,
            data: Arc::new(out.into_inner()),
            ext: "png",
        })
    }

    pub fn mime(&self) -> &'static str {
        match self.ext {
            "jpg" => "image/jpeg",
            "gif" => "image/gif",
            _ => "image/png",
        }
    }

    /// Natural size in points at 96 dpi.
    pub fn points(&self) -> (f32, f32) {
        (self.width.max(1) as f32 * 0.75, self.height.max(1) as f32 * 0.75)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Align {
    #[default]
    Auto,
    Left,
    Center,
    Right,
    Justify,
}

/// Paragraph geometry in points; `None` means "use the default".
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ParaFmt {
    pub align: Align,
    pub before: Option<f32>,
    pub after: Option<f32>,
    pub indent: f32,
    pub first: f32,
    /// Line height as a multiple of the font size.
    pub line: Option<f32>,
}

#[derive(Clone, Debug)]
pub enum Block {
    Heading { level: u8, inlines: Vec<Inline>, fmt: ParaFmt },
    Para { inlines: Vec<Inline>, fmt: ParaFmt },
    Code { lang: Option<String>, text: String },
    Quote(Vec<Block>),
    List { start: Option<u64>, items: Vec<Vec<Block>> },
    Table(Table),
    Image(ImageRef),
    Rule,
    PageBreak,
}

impl Block {
    pub fn para(inlines: Vec<Inline>) -> Block {
        Block::Para { inlines, fmt: ParaFmt::default() }
    }
}

#[derive(Clone, Debug, Default)]
pub struct Table {
    pub rows: Vec<Vec<Cell>>,
    pub header: bool,
    /// Relative column widths; empty when unknown.
    pub widths: Vec<f32>,
    pub borderless: bool,
}

impl Table {
    pub fn columns(&self) -> usize {
        // Rowspans occupy columns of the next rows, so the widest row decides.
        self.rows
            .iter()
            .map(|r| r.iter().map(|c| c.colspan.max(1) as usize).sum())
            .max()
            .unwrap_or(0)
            .max(self.widths.len())
    }

    /// Plain text grid with spans expanded, for spreadsheets and Markdown.
    pub fn grid(&self) -> Vec<Vec<String>> {
        let cols = self.columns();
        let mut grid: Vec<Vec<Option<String>>> = vec![vec![None; cols]; self.rows.len()];
        for (y, row) in self.rows.iter().enumerate() {
            let mut x = 0;
            for cell in row {
                while x < cols && grid[y][x].is_some() {
                    x += 1;
                }
                for dy in 0..cell.rowspan.max(1) as usize {
                    for dx in 0..cell.colspan.max(1) as usize {
                        if let Some(slot) = grid.get_mut(y + dy).and_then(|r| r.get_mut(x + dx)) {
                            let own = dx == 0 && dy == 0;
                            *slot = Some(if own { plain_blocks(&cell.blocks) } else { String::new() });
                        }
                    }
                }
                x += cell.colspan.max(1) as usize;
            }
        }
        grid.into_iter().map(|r| r.into_iter().map(Option::unwrap_or_default).collect()).collect()
    }
}

#[derive(Clone, Debug)]
pub struct Cell {
    pub blocks: Vec<Block>,
    pub colspan: u16,
    pub rowspan: u16,
    pub fill: Option<[u8; 3]>,
    pub align: Align,
}

impl Cell {
    pub fn new(blocks: Vec<Block>) -> Cell {
        Cell { blocks, colspan: 1, rowspan: 1, fill: None, align: Align::Auto }
    }
    pub fn text(s: impl Into<String>) -> Cell {
        Cell::new(vec![Block::para(vec![Inline::text(s)])])
    }
}

/// A picture placed in the text; `width` and `height` are in points.
#[derive(Clone, Debug)]
pub struct ImageRef {
    pub id: usize,
    pub width: Option<f32>,
    pub height: Option<f32>,
    pub alt: String,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Style {
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    pub strike: bool,
    pub code: bool,
    pub sup: bool,
    pub sub: bool,
    pub color: Option<[u8; 3]>,
    pub highlight: Option<[u8; 3]>,
    pub size: Option<f32>,
    pub font: Option<Arc<str>>,
}

#[derive(Clone, Debug)]
pub enum Inline {
    Text { text: String, style: Style, link: Option<Arc<str>> },
    Break,
    Image(ImageRef),
    Note(Vec<Inline>),
    /// Current page number, in headers and footers.
    PageNumber,
    PageCount,
}

impl Inline {
    pub fn text(s: impl Into<String>) -> Inline {
        Inline::Text { text: s.into(), style: Style::default(), link: None }
    }
}

/// Appends text, extending the previous run when nothing differs.
pub fn push_text(out: &mut Vec<Inline>, text: &str, style: &Style, link: &Option<Arc<str>>) {
    if text.is_empty() {
        return;
    }
    if let Some(Inline::Text { text: t, style: s, link: l }) = out.last_mut()
        && s == style
        && l == link
    {
        t.push_str(text);
        return;
    }
    out.push(Inline::Text { text: text.to_string(), style: style.clone(), link: link.clone() });
}

pub fn plain(inlines: &[Inline]) -> String {
    let mut s = String::new();
    for i in inlines {
        match i {
            Inline::Text { text, .. } => s.push_str(text),
            Inline::Break => s.push('\n'),
            Inline::Image(r) => s.push_str(&r.alt),
            Inline::Note(_) | Inline::PageNumber | Inline::PageCount => {}
        }
    }
    s
}

pub fn plain_blocks(blocks: &[Block]) -> String {
    let mut parts = Vec::new();
    for b in blocks {
        match b {
            Block::Heading { inlines, .. } | Block::Para { inlines, .. } => parts.push(plain(inlines)),
            Block::Code { text, .. } => parts.push(text.clone()),
            Block::Quote(b) => parts.push(plain_blocks(b)),
            Block::List { items, .. } => parts.extend(items.iter().map(|i| plain_blocks(i))),
            Block::Table(t) => parts.extend(t.grid().iter().map(|r| r.join("\t"))),
            Block::Image(i) => parts.push(i.alt.clone()),
            Block::Rule | Block::PageBreak => {}
        }
    }
    parts.retain(|p| !p.trim().is_empty());
    parts.join("\n")
}

/// True for scripts written from right to left.
pub fn is_rtl(c: char) -> bool {
    matches!(c, '\u{0590}'..='\u{08FF}' | '\u{FB1D}'..='\u{FDFF}' | '\u{FE70}'..='\u{FEFF}')
}

pub fn mostly_rtl(s: &str) -> bool {
    let (mut rtl, mut ltr) = (0usize, 0usize);
    for c in s.chars().filter(|c| c.is_alphabetic()).take(4000) {
        if is_rtl(c) { rtl += 1 } else { ltr += 1 }
    }
    rtl > ltr
}

impl Document {
    pub fn add_image(&mut self, data: Vec<u8>) -> Option<usize> {
        self.images.push(Picture::load(data)?);
        Some(self.images.len() - 1)
    }

    /// Runs `f` on every table, nested ones included.
    pub fn tables(&self) -> Vec<&Table> {
        fn walk<'a>(blocks: &'a [Block], out: &mut Vec<&'a Table>) {
            for b in blocks {
                match b {
                    Block::Table(t) => out.push(t),
                    Block::Quote(b) => walk(b, out),
                    Block::List { items, .. } => items.iter().for_each(|i| walk(i, out)),
                    _ => {}
                }
            }
        }
        let mut out = Vec::new();
        walk(&self.blocks, &mut out);
        out
    }

    /// The stated title, or the first heading.
    pub fn title(&self) -> Option<String> {
        self.meta.title.clone().filter(|t| !t.trim().is_empty()).or_else(|| {
            self.blocks.iter().find_map(|b| match b {
                Block::Heading { inlines, .. } => Some(plain(inlines)),
                _ => None,
            })
        })
    }

    pub fn rtl(&self) -> bool {
        let mut sample = String::new();
        for b in self.blocks.iter().take(80) {
            sample.push_str(&plain_blocks(std::slice::from_ref(b)));
            if sample.len() > 8000 {
                break;
            }
        }
        mostly_rtl(&sample)
    }

    pub fn lang(&self) -> String {
        self.meta
            .lang
            .as_deref()
            .and_then(|l| l.split(['-', '_']).next())
            .filter(|l| (2..=3).contains(&l.len()) && l.chars().all(|c| c.is_ascii_alphabetic()))
            .map(str::to_ascii_lowercase)
            .unwrap_or_else(|| if self.rtl() { "ar".into() } else { "en".into() })
    }
}

/// Parses `#rgb`, `#rrggbb`, bare hex and `rgb(r, g, b)`.
pub fn parse_color(s: &str) -> Option<[u8; 3]> {
    let s = s.trim();
    if let Some(body) = s.strip_prefix("rgb").and_then(|b| b.trim_start_matches('a').strip_prefix('(')) {
        let mut it = body.trim_end_matches(')').split([',', ' ', '/']).filter(|p| !p.is_empty());
        let mut next = || it.next()?.trim().parse::<f32>().ok().map(|v| v.clamp(0.0, 255.0) as u8);
        return Some([next()?, next()?, next()?]);
    }
    let h = s.strip_prefix('#').unwrap_or(s);
    if !h.is_ascii() {
        return None;
    }
    let p = |r: std::ops::Range<usize>| u8::from_str_radix(h.get(r)?, 16).ok();
    match h.len() {
        6 => Some([p(0..2)?, p(2..4)?, p(4..6)?]),
        3 => Some([p(0..1)? * 17, p(1..2)? * 17, p(2..3)? * 17]),
        _ => None,
    }
}

/// Renumbers pictures when a document is appended to another.
pub(crate) fn shift_images(blocks: &mut [Block], by: usize) {
    fn inl(list: &mut [Inline], by: usize) {
        for i in list {
            if let Inline::Image(r) = i {
                r.id += by;
            }
        }
    }
    for b in blocks {
        match b {
            Block::Heading { inlines, .. } | Block::Para { inlines, .. } => inl(inlines, by),
            Block::Image(r) => r.id += by,
            Block::Quote(b) => shift_images(b, by),
            Block::List { items, .. } => items.iter_mut().for_each(|i| shift_images(i, by)),
            Block::Table(t) => t.rows.iter_mut().flatten().for_each(|c| shift_images(&mut c.blocks, by)),
            _ => {}
        }
    }
}

/// Rebuilds nested lists from items that only state their indent (PDF, RTF).
#[derive(Default)]
pub(crate) struct ListBuilder {
    /// Open lists: indent, and whether they are numbered.
    open: Vec<(f32, bool)>,
}

impl ListBuilder {
    pub fn reset(&mut self) {
        self.open.clear();
    }

    pub fn item(&mut self, blocks: &mut Vec<Block>, x: f32, number: Option<u64>, inlines: Vec<Inline>) {
        while self.open.len() > 1 && self.open.last().is_some_and(|l| l.0 > x + 4.0) {
            self.open.pop();
        }
        let deeper = self.open.last().is_some_and(|l| x > l.0 + 4.0);
        let mut target = blocks;
        for _ in 0..self.open.len().saturating_sub(usize::from(!deeper)) {
            if !matches!(target.last(), Some(Block::List { items, .. }) if !items.is_empty()) {
                break;
            }
            let Some(Block::List { items, .. }) = target.last_mut() else { unreachable!() };
            target = items.last_mut().unwrap();
        }
        let block = vec![Block::para(inlines)];
        match target.last_mut() {
            Some(Block::List { items, start }) if !deeper && !self.open.is_empty() && start.is_some() == number.is_some() => {
                items.push(block);
            }
            _ => target.push(Block::List { start: number, items: vec![block] }),
        }
        if deeper || self.open.is_empty() {
            self.open.push((x, number.is_some()));
        } else if let Some(l) = self.open.last_mut() {
            *l = (x, number.is_some());
        }
    }
}

impl Cell {
    /// The alignment of the cell, or the one shared by its paragraphs.
    pub fn alignment(&self) -> Align {
        match (self.align, self.blocks.first()) {
            (Align::Auto, Some(Block::Para { fmt, .. })) => fmt.align,
            (a, _) => a,
        }
    }
}
