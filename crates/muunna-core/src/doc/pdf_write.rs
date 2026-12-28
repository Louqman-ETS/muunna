//! Document to PDF, typeset by Typst (as a library: no program to install, no network access).
//!
//! The document is turned into Typst markup in which every piece of user text is a string literal,
//! so nothing in the source file can be interpreted as code.

use super::*;
use crate::{Error, Result};
use html_write::safe_link;
use std::fmt::Write;
use std::sync::OnceLock;
use typst::diag::{FileError, FileResult};
use typst::foundations::{Bytes, Datetime, Duration, Smart};
use typst::syntax::{FileId, RootedPath, Source, VirtualPath, VirtualRoot};
use typst::text::{Font, FontBook};
use typst::utils::LazyHash;
use typst::{Library, LibraryExt, World};
use typst_kit::fonts::FontStore;
use typst_layout::PagedDocument;

/// Font files built into the program, from `fonts/`.
macro_rules! shipped {
    ($($name:literal)*) => { [$(&include_bytes!(concat!("../../fonts/", $name))[..]),*] };
}

fn ship(s: &mut FontStore, files: &[&'static [u8]]) {
    for data in files {
        for font in Font::iter(Bytes::new(*data)) {
            let info = font.info().clone();
            s.push((font, info));
        }
    }
}

/// The fonts of the system plus the ones shipped with the app, scanned once per process.
pub(crate) fn fonts() -> &'static FontStore {
    static FONTS: OnceLock<FontStore> = OnceLock::new();
    FONTS.get_or_init(|| {
        let mut s = FontStore::new();
        // The variable font of the Windows 11 interface answers to the same name as Segoe UI, but the
        // weights made from it have no name in a PDF: other programs could not tell what is bold.
        s.extend(typst_kit::fonts::system().filter(|(p, _)| !p.path.file_name().is_some_and(|n| n.eq_ignore_ascii_case("seguivar.ttf"))));
        // A computer without any usual font still gets letters.
        ship(&mut s, &shipped!["LibertinusSerif-Regular.otf" "LibertinusSerif-Bold.otf" "LibertinusSerif-Italic.otf" "LibertinusSerif-BoldItalic.otf" "DejaVuSansMono.ttf" "DejaVuSansMono-Bold.ttf"]);
        #[cfg(target_os = "macos")]
        mac_fonts(&mut s);
        s
    })
}

/// Calibri and Cambria are the usual fonts of Word files, and a Mac only has them inside Word. Without
/// Word, Carlito and Caladea take the same room, letter for letter.
#[cfg(target_os = "macos")]
fn mac_fonts(s: &mut FontStore) {
    let inside = "Contents/Resources/DFonts";
    let word = ["/Applications/Microsoft Word.app", "/Applications/Microsoft Excel.app", "/Applications/Microsoft PowerPoint.app"].iter().map(|a| std::path::Path::new(a).join(inside)).find(|p| p.is_dir());
    if let Some(dir) = word {
        s.extend(typst_kit::fonts::scan(&dir));
    }
    ship(s, &shipped!["Carlito-Regular.ttf" "Carlito-Bold.ttf" "Carlito-Italic.ttf" "Carlito-BoldItalic.ttf" "Caladea-Regular.ttf" "Caladea-Bold.ttf" "Caladea-Italic.ttf" "Caladea-BoldItalic.ttf"]);
}

/// Loads the fonts ahead of the first conversion.
pub fn warm_up() {
    fonts();
}

struct DocWorld {
    library: LazyHash<Library>,
    source: Source,
    files: Vec<(FileId, Bytes)>,
}

fn file_id(name: &str) -> FileId {
    RootedPath::new(VirtualRoot::Project, VirtualPath::new(name).expect("static path")).intern()
}

impl World for DocWorld {
    fn library(&self) -> &LazyHash<Library> {
        &self.library
    }
    fn book(&self) -> &LazyHash<FontBook> {
        fonts().book()
    }
    fn main(&self) -> FileId {
        self.source.id()
    }
    fn source(&self, id: FileId) -> FileResult<Source> {
        if id == self.source.id() { Ok(self.source.clone()) } else { Err(FileError::AccessDenied) }
    }
    fn file(&self, id: FileId) -> FileResult<Bytes> {
        self.files.iter().find(|f| f.0 == id).map(|f| f.1.clone()).ok_or(FileError::AccessDenied)
    }
    fn font(&self, index: usize) -> Option<Font> {
        fonts().font(index)
    }
    fn today(&self, _: Option<Duration>) -> Option<Datetime> {
        None
    }
}

pub fn write(doc: &Document) -> Result<Vec<u8>> {
    let markup = markup(doc);
    compile(markup, &doc.images)
}

/// One page per picture, each exactly the size of the picture.
pub fn from_images(images: &[Picture]) -> Result<Vec<u8>> {
    let mut s = String::new();
    for (i, p) in images.iter().enumerate() {
        let (w, h) = p.points();
        // PDF viewers refuse pages above 200 inches.
        let k = (14400.0 / w.max(h)).min(1.0);
        let _ = write!(
            s,
            "#page(width:{0}pt,height:{1}pt,margin:0pt)[#image(\"/i{i}.{2}\",width:{0}pt,height:{1}pt)]\n",
            w * k,
            h * k,
            p.ext
        );
    }
    compile(s, images)
}

fn compile(markup: String, images: &[Picture]) -> Result<Vec<u8>> {
    struct Shared(Arc<Vec<u8>>);
    impl AsRef<[u8]> for Shared {
        fn as_ref(&self) -> &[u8] {
            &self.0
        }
    }
    let world = DocWorld {
        library: LazyHash::new(Library::default()),
        source: Source::new(file_id("main.typ"), markup),
        files: images
            .iter()
            .enumerate()
            .map(|(i, p)| (file_id(&format!("i{i}.{}", p.ext)), Bytes::new(Shared(p.data.clone()))))
            .collect(),
    };
    let fail = |e: &[typst::diag::SourceDiagnostic]| {
        Error::Other(format!("PDF layout failed: {}", e.first().map_or("", |d| d.message.as_str())))
    };
    let paged: PagedDocument = typst::compile(&world).output.map_err(|e| fail(&e))?;
    let options = typst_pdf::PdfOptions { creator: Smart::Custom(Some("Muunna".into())), ..Default::default() };
    let pdf = typst_pdf::pdf(&paged, &options).map_err(|e| fail(&e))?;
    // Typst memoises between runs, which would keep every converted document in memory.
    typst::comemo::evict(2);
    Ok(pdf)
}

fn lit(s: &str) -> String {
    let mut o = String::with_capacity(s.len() + 2);
    o.push('"');
    for c in s.chars() {
        match c {
            '"' => o.push_str("\\\""),
            '\\' => o.push_str("\\\\"),
            '\n' => o.push_str("\\n"),
            '\r' => {}
            '\t' => o.push_str("\\t"),
            c if c.is_control() => {}
            c => o.push(c),
        }
    }
    o.push('"');
    o
}

fn rgb([r, g, b]: [u8; 3]) -> String {
    format!("rgb({r},{g},{b})")
}

fn markup(doc: &Document) -> String {
    let mut m = Markup { doc, rtl: doc.rtl(), cell: false };
    let page = doc.meta.page.unwrap_or_default();
    let size = doc.meta.size.unwrap_or(10.5).clamp(5.0, 40.0);
    let mut s = String::with_capacity(4096);

    let mut fonts: Vec<String> = doc.meta.font.iter().map(|f| lit(f)).collect();
    // Metric-compatible stand-ins first, then the interface fonts of each system.
    match doc.meta.font.as_deref() {
        Some("Calibri") => fonts.push(lit("Carlito")),
        Some("Cambria") => fonts.extend([lit("Caladea"), lit("Liberation Serif"), lit("Libertinus Serif")]),
        Some("Times New Roman" | "Times") => fonts.extend([lit("Times"), lit("Liberation Serif")]),
        Some("Arial" | "Helvetica") => fonts.extend([lit("Helvetica"), lit("Liberation Sans")]),
        _ => {}
    }
    for f in ["Helvetica Neue", "Segoe UI", "Inter", "Noto Sans", "Liberation Sans", "DejaVu Sans", "Geeza Pro", "Noto Sans Arabic", "Noto Naskh Arabic", "Libertinus Serif"] {
        fonts.push(lit(f));
    }
    let _ = write!(
        s,
        "#set document(title:{},author:{})\n",
        doc.title().map_or("none".into(), |t| lit(&t)),
        doc.meta.author.as_ref().map_or("()".into(), |a| lit(a)),
    );
    let mut head = String::new();
    if !doc.meta.header.is_empty() {
        let mut b = String::new();
        m.blocks(&doc.meta.header, &mut b);
        let _ = write!(head, ",header:[{b}]");
    }
    if !doc.meta.footer.is_empty() {
        let mut b = String::new();
        m.blocks(&doc.meta.footer, &mut b);
        let _ = write!(head, ",footer:[{b}]");
    }
    let _ = write!(
        s,
        "#set page(width:{}pt,height:{}pt,margin:(top:{}pt,right:{}pt,bottom:{}pt,left:{}pt){head})\n",
        page.width, page.height, page.top, page.right, page.bottom, page.left
    );
    let _ = write!(
        s,
        "#set text(font:({},),size:{size}pt,lang:{},dir:{},fallback:true)\n",
        fonts.join(","),
        lit(&doc.lang()),
        if m.rtl { "rtl" } else { "ltr" }
    );
    s.push_str(
        "#set par(leading:.68em,spacing:1.05em)\n\
         #show heading:set text(weight:\"bold\")\n\
         #show heading:set block(above:1.5em,below:.8em,sticky:true)\n\
         #show heading.where(level:1):set text(size:1.9em)\n\
         #show heading.where(level:2):set text(size:1.42em)\n\
         #show heading.where(level:3):set text(size:1.2em)\n\
         #show heading.where(level:4):set text(size:1.05em)\n\
         #show raw:set text(font:(\"Menlo\",\"Consolas\",\"DejaVu Sans Mono\"),size:.92em)\n\
         #show raw.where(block:true):it=>block(width:100%,fill:rgb(245,245,247),radius:4pt,inset:9pt,breakable:true,align(left,text(dir:ltr,it)))\n\
         #show link:set text(fill:rgb(5,99,193))\n\
         #set table(stroke:.5pt+rgb(190,190,195),inset:(x:6pt,y:5pt))\n\
         #show table:set par(justify:false,spacing:.6em)\n\
         #set list(marker:([•],[◦],[▪]),indent:.6em)\n#set enum(indent:.6em)\n",
    );
    m.blocks(&doc.blocks, &mut s);
    s
}

struct Markup<'a> {
    doc: &'a Document,
    rtl: bool,
    cell: bool,
}

impl Markup<'_> {
    fn image(&self, r: &ImageRef, inline: bool) -> String {
        let p = &self.doc.images[r.id];
        let (nw, _) = p.points();
        let w = r.width.or_else(|| r.height.map(|h| h * p.width as f32 / p.height.max(1) as f32)).unwrap_or(nw).max(1.0);
        let file = format!("\"/i{}.{}\"", r.id, p.ext);
        let ratio = p.height.max(1) as f32 / p.width.max(1) as f32;
        // A stated height wins over the natural ratio when the source stretches the picture.
        let h = r.height.filter(|_| r.width.is_some()).unwrap_or(w * ratio);
        let alt = if r.alt.is_empty() { "none".into() } else { lit(&r.alt) };
        let max_h = self.doc.meta.page.unwrap_or_default();
        let max_h = (max_h.height - max_h.top - max_h.bottom).max(50.0) * 0.96;
        let body = format!(
            "#layout(z=>{{let k=calc.min(1,z.width/{w}pt,{max_h}/{h});image({file},width:{w}pt*k,height:{h}pt*k,fit:\"stretch\",alt:{alt})}})"
        );
        if inline {
            // Inline pictures cannot ask for the free width, so the page width bounds them.
            let page = self.doc.meta.page.unwrap_or_default().content_width();
            let k = (page / w).min(1.0) * if self.cell { 0.5f32.max((120.0 / w).min(1.0)) } else { 1.0 };
            return format!("#box(image({file},width:{}pt,height:{}pt,fit:\"stretch\",alt:{alt}));", w * k, h * k);
        }
        body
    }

    fn inlines(&self, list: &[Inline], heading: bool) -> String {
        let mut o = String::new();
        for i in list {
            match i {
                Inline::Text { text, style, link } => {
                    let text = if self.rtl || !text.contains('\u{2003}') { text.clone() } else { text.replace('\u{2003}', "\u{2003}\u{200b}") };
                    let mut s = if style.code { format!("#raw({});", lit(&text)) } else { format!("#{};", lit(&text)) };
                    let mut a = String::new();
                    if style.bold && !heading {
                        a.push_str("weight:\"bold\",");
                    }
                    if style.italic {
                        a.push_str("style:\"italic\",");
                    }
                    if let Some(c) = style.color.filter(|_| link.is_none()) {
                        let _ = write!(a, "fill:{},", rgb(c));
                    }
                    if let Some(z) = style.size {
                        let _ = write!(a, "size:{}pt,", z.clamp(2.0, 300.0));
                    }
                    if let Some(f) = &style.font {
                        let _ = write!(a, "font:({},\"Liberation Sans\",\"Libertinus Serif\"),", lit(f));
                    }
                    if !a.is_empty() {
                        s = format!("#text({a})[{s}];");
                    }
                    if style.sup {
                        s = format!("#super[{s}];");
                    } else if style.sub {
                        s = format!("#sub[{s}];");
                    }
                    if style.underline && link.is_none() {
                        s = format!("#underline[{s}];");
                    }
                    if style.strike {
                        s = format!("#strike[{s}];");
                    }
                    if let Some(c) = style.highlight {
                        s = format!("#highlight(fill:{})[{s}];", rgb(c));
                    }
                    if let Some(l) = link.as_deref().filter(|l| safe_link(l) && l.contains(':')) {
                        s = format!("#link({})[{s}];", lit(l));
                    }
                    o.push_str(&s);
                }
                Inline::Break => o.push_str("#linebreak();"),
                Inline::Image(r) => o.push_str(&self.image(r, true)),
                Inline::Note(n) => {
                    let _ = write!(o, "#footnote[{}];", self.inlines(n, false));
                }
                Inline::PageNumber => o.push_str("#context counter(page).display();"),
                Inline::PageCount => o.push_str("#context counter(page).final().first();"),
            }
        }
        o
    }

    fn para(&self, inlines: &[Inline], fmt: &ParaFmt) -> String {
        let text = plain(inlines);
        let rtl = mostly_rtl(&text);
        let mut set = String::new();
        if rtl != self.rtl && text.chars().any(char::is_alphabetic) {
            let _ = write!(set, "#set text(dir:{});", if rtl { "rtl" } else { "ltr" });
        }
        match fmt.align {
            Align::Center => set.push_str("#set align(center);"),
            Align::Right => set.push_str("#set align(right);"),
            Align::Justify => set.push_str("#set par(justify:true);"),
            // Word's "left" means "start" in right-to-left text.
            Align::Left | Align::Auto => {}
        }
        if fmt.first > 0.5 {
            let _ = write!(set, "#set par(first-line-indent:(amount:{}pt,all:true));", fmt.first);
        } else if fmt.first < -0.5 {
            let _ = write!(set, "#set par(hanging-indent:{}pt);", -fmt.first);
        }
        if let Some(l) = fmt.line.filter(|l| (0.5..6.0).contains(l)) {
            // A line of 1.0 in Word is about 1.2 em from baseline to baseline.
            let _ = write!(set, "#set par(leading:{:.3}em);", (l * 1.2 - 0.72).max(0.15));
        }
        let mut args = String::new();
        if let Some(v) = fmt.before {
            let _ = write!(args, "above:{}pt+.3em,", v.min(200.0));
        }
        if let Some(v) = fmt.after {
            let _ = write!(args, "below:{}pt+{:.3}em,", v.min(200.0), (fmt.line.unwrap_or(1.15).clamp(0.8, 3.0) * 1.2 - 0.72));
        }
        let indent = fmt.indent + fmt.first.min(0.0);
        if indent > 0.5 {
            let _ = write!(args, "inset:({}:{}pt),", if self.rtl { "right" } else { "left" }, indent.min(300.0));
        }
        let body = self.inlines(inlines, false);
        if args.is_empty() && set.is_empty() {
            return format!("{body}#parbreak()\n");
        }
        format!("#block(width:100%,{args})[{set}{body}]\n")
    }

    fn blocks(&mut self, list: &[Block], o: &mut String) {
        for (i, b) in list.iter().enumerate() {
            match b {
                Block::Heading { level, inlines, fmt } => {
                    let align = match fmt.align {
                        Align::Center => "#set align(center);",
                        Align::Right => "#set align(right);",
                        _ => "",
                    };
                    let _ = write!(o, "#[{align}#heading(level:{})[{}]]\n", (*level).max(1), self.inlines(inlines, true));
                }
                Block::Para { inlines, .. } if inlines.is_empty() => {
                    // Blank lines are kept, but not at the top of a page.
                    if i > 0 && !self.cell {
                        o.push_str("#v(1.1em,weak:false)\n");
                    }
                }
                Block::Para { inlines, fmt } => o.push_str(&self.para(inlines, fmt)),
                Block::Code { lang, text } => {
                    let lang = lang.as_ref().map(|l| format!("lang:{},", lit(l))).unwrap_or_default();
                    let _ = write!(o, "#raw(block:true,{lang}{})\n", lit(text.trim_end_matches('\n')));
                }
                Block::Quote(b) => {
                    let mut s = String::new();
                    self.blocks(b, &mut s);
                    let side = if self.rtl { "right" } else { "left" };
                    let _ = write!(o, "#block(width:100%,inset:({side}:11pt,y:3pt),stroke:({side}:2.5pt+rgb(200,200,205)))[#set text(fill:rgb(85,85,90));{s}]\n");
                }
                Block::List { start, items } => {
                    let tight = items.iter().all(|i| i.len() <= 1 || i[1..].iter().all(|b| matches!(b, Block::List { .. })));
                    match start {
                        Some(s) => {
                            let _ = write!(o, "#enum(tight:{tight},start:{s},");
                        }
                        None => {
                            let _ = write!(o, "#list(tight:{tight},");
                        }
                    }
                    for item in items {
                        let mut s = String::new();
                        if tight && let Some(Block::Para { inlines, .. }) = item.first() {
                            s.push_str(&self.inlines(inlines, false));
                            self.blocks(&item[1..], &mut s);
                        } else {
                            self.blocks(item, &mut s);
                        }
                        let _ = write!(o, "[{s}],");
                    }
                    o.push_str(")\n");
                }
                Block::Table(t) => self.table(t, o),
                Block::Image(r) => {
                    o.push_str(&self.image(r, false));
                    o.push('\n');
                }
                Block::Rule => o.push_str("#line(length:100%,stroke:.6pt+rgb(190,190,195))\n"),
                Block::PageBreak => {
                    if !self.cell {
                        o.push_str("#pagebreak(weak:true)\n");
                    }
                }
            }
        }
    }

    fn table(&mut self, t: &Table, o: &mut String) {
        let cols = t.columns();
        if cols == 0 {
            return;
        }
        let columns: String = if t.widths.len() == cols && t.widths.iter().all(|w| *w > 0.0) {
            t.widths.iter().map(|w| format!("{w:.2}fr,")).collect()
        } else if cols <= 12 {
            // Columns share the width according to their longest text.
            let grid = t.grid();
            let mut len: Vec<f32> = (0..cols)
                .map(|c| {
                    grid.iter().take(500).filter_map(|r| r.get(c)).map(|s| s.lines().map(|l| l.chars().count()).max().unwrap_or(0)).max().unwrap_or(1) as f32
                })
                .collect();
            let total: f32 = len.iter().map(|l| l.max(3.0)).sum();
            if total < 70.0 {
                "auto,".repeat(cols)
            } else {
                len.iter_mut().for_each(|l| *l = l.clamp(5.0, 60.0).sqrt());
                len.iter().map(|l| format!("{l:.2}fr,")).collect()
            }
        } else {
            "1fr,".repeat(cols)
        };
        let small = match cols {
            0..=7 => "",
            8..=12 => "#set text(size:.8em);",
            13..=20 => "#set text(size:.6em);",
            _ => "#set text(size:.42em);",
        };
        let stroke = if t.borderless { "stroke:none," } else { "" };
        let _ = write!(o, "#block(width:100%)[{small}#table(columns:({columns}),{stroke}");
        let was = std::mem::replace(&mut self.cell, true);
        let mut open = vec![0u16; cols];
        for (y, row) in t.rows.iter().enumerate() {
            let head = t.header && y == 0 && row.iter().all(|c| c.rowspan <= 1);
            if head {
                o.push_str("table.header(");
            }
            let mut x = 0;
            let skip = |x: &mut usize, open: &mut Vec<u16>| {
                while *x < cols && open[*x] > 0 {
                    open[*x] -= 1;
                    *x += 1;
                }
            };
            for c in row {
                skip(&mut x, &mut open);
                if x >= cols {
                    break;
                }
                let span = (c.colspan.max(1) as usize).min(cols - x);
                let mut s = String::new();
                self.blocks(&c.blocks, &mut s);
                if t.header && y == 0 {
                    s = format!("#set text(weight:\"bold\");{s}");
                }
                let mut a = String::new();
                if span > 1 {
                    let _ = write!(a, "colspan:{span},");
                }
                // A span may not run past the last row.
                let rows = (c.rowspan.max(1) as usize).min(t.rows.len() - y);
                if rows > 1 {
                    let _ = write!(a, "rowspan:{rows},");
                }
                if let Some(f) = c.fill.or((t.header && y == 0).then_some([243, 243, 245])) {
                    let _ = write!(a, "fill:{},", rgb(f));
                }
                match c.align {
                    Align::Center => a.push_str("align:center,"),
                    Align::Right => a.push_str("align:right,"),
                    _ => {}
                }
                let _ = write!(o, "table.cell({a})[{s}],");
                for slot in &mut open[x..x + span] {
                    *slot = rows as u16 - 1;
                }
                x += span;
            }
            // Short rows are completed, or the following cells would slide up.
            while x < cols {
                skip(&mut x, &mut open);
                if x < cols {
                    o.push_str("[],");
                    x += 1;
                }
            }
            if head {
                o.push_str("),");
            }
        }
        self.cell = was;
        o.push_str(")]\n");
    }
}
