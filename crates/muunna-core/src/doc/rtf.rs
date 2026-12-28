//! Rich Text Format, read and write.

use super::*;
use crate::{Result, invalid};

#[derive(Clone)]
struct State {
    style: Style,
    fmt: ParaFmt,
    skip: bool,
    /// Fallback characters that follow a `\u` escape.
    uc: usize,
    dest: Dest,
    in_table: bool,
    hidden: bool,
    list: bool,
    outline: Option<u8>,
    mono: bool,
    link: Option<Arc<str>>,
}

#[derive(Clone, Copy, PartialEq)]
enum Dest {
    Text,
    Fonts,
    Colors,
    Picture,
    Title,
    Author,
    Instr,
    Marker,
}

pub fn read(data: &[u8]) -> Result<Document> {
    if !data.starts_with(b"{\\rtf") {
        return Err(invalid("not an RTF file"));
    }
    let mut p = Parser {
        doc: Document::default(),
        line: Vec::new(),
        bytes: Vec::new(),
        colors: vec![None],
        rgb: [0; 3],
        rgb_set: false,
        fonts: Default::default(),
        font_id: 0,
        font_name: String::new(),
        row: Vec::new(),
        cell: Vec::new(),
        table: Table::default(),
        encoding: encoding_rs::WINDOWS_1252,
        pic: Vec::new(),
        pic_goal: (None, None),
        text: String::new(),
        marker: None,
        lists: ListBuilder::default(),
        default_size: None,
    };
    p.run(data);
    Ok(p.doc)
}

struct Parser {
    doc: Document,
    line: Vec<Inline>,
    /// Pending bytes in the document's code page.
    bytes: Vec<u8>,
    colors: Vec<Option<[u8; 3]>>,
    rgb: [u8; 3],
    rgb_set: bool,
    fonts: std::collections::HashMap<i32, String>,
    font_id: i32,
    font_name: String,
    row: Vec<Cell>,
    cell: Vec<Block>,
    table: Table,
    encoding: &'static encoding_rs::Encoding,
    pic: Vec<u8>,
    pic_goal: (Option<f32>, Option<f32>),
    text: String,
    /// The mark of the current list item, when the file states it apart.
    marker: Option<String>,
    lists: ListBuilder,
    default_size: Option<f32>,
}

impl Parser {
    fn run(&mut self, data: &[u8]) {
        let mut st = State {
            style: Style::default(),
            fmt: ParaFmt::default(),
            skip: false,
            uc: 1,
            dest: Dest::Text,
            in_table: false,
            hidden: false,
            list: false,
            outline: None,
            mono: false,
            link: None,
        };
        let mut stack: Vec<State> = Vec::new();
        let mut i = 0;
        let mut drop = 0usize;
        let mut star = false;
        while i < data.len() {
            let c = data[i];
            match c {
                b'{' => {
                    self.flush(&st);
                    if stack.len() < 2000 {
                        stack.push(st.clone());
                    }
                    i += 1;
                    star = false;
                }
                b'}' => {
                    self.flush(&st);
                    let old = st.dest;
                    let prev = stack.pop();
                    if let Some(p) = prev {
                        // The paragraph and table state belongs to the text, not to the group.
                        st = p;
                    }
                    if old != st.dest {
                        self.end_dest(old, &mut st);
                    }
                    i += 1;
                }
                b'\\' => {
                    let n = *data.get(i + 1).unwrap_or(&b' ');
                    if n.is_ascii_alphabetic() {
                        let s = i + 1;
                        let mut e = s;
                        while e < data.len() && data[e].is_ascii_alphabetic() {
                            e += 1;
                        }
                        let word = std::str::from_utf8(&data[s..e]).unwrap_or("").to_string();
                        let ns = e;
                        if e < data.len() && data[e] == b'-' {
                            e += 1;
                        }
                        while e < data.len() && data[e].is_ascii_digit() {
                            e += 1;
                        }
                        let num: Option<i32> = std::str::from_utf8(&data[ns..e]).ok().and_then(|s| s.parse().ok());
                        if e < data.len() && data[e] == b' ' {
                            e += 1;
                        }
                        i = e;
                        if word == "bin" {
                            let n = num.unwrap_or(0).max(0) as usize;
                            let end = (i + n).min(data.len());
                            if st.dest == Dest::Picture {
                                self.pic.extend_from_slice(&data[i..end]);
                            }
                            i = end;
                            continue;
                        }
                        if word == "u" {
                            self.flush(&st);
                            let v = num.unwrap_or(0);
                            let code = if v < 0 { (v + 65536) as u32 } else { v as u32 };
                            self.unicode(code, &st);
                            drop = st.uc;
                            continue;
                        }
                        drop = 0;
                        self.flush(&st);
                        self.control(&word, num, &mut st, star);
                        star = false;
                    } else {
                        i += 2;
                        match n {
                            b'\'' => {
                                let h = data.get(i..i + 2).and_then(|h| std::str::from_utf8(h).ok()).and_then(|h| u8::from_str_radix(h, 16).ok());
                                i += 2;
                                if drop > 0 {
                                    drop -= 1;
                                } else if let Some(b) = h {
                                    self.byte(b, &st);
                                }
                            }
                            b'*' => star = true,
                            b'~' => {
                                self.flush(&st);
                                self.put("\u{a0}", &st);
                            }
                            b'_' => {
                                self.flush(&st);
                                self.put("\u{2011}", &st);
                            }
                            b'\\' | b'{' | b'}' => self.byte(n, &st),
                            b'\n' | b'\r' => {
                                self.flush(&st);
                                self.end_para(&st);
                            }
                            _ => {}
                        }
                    }
                }
                b'\n' | b'\r' => i += 1,
                _ => {
                    i += 1;
                    if drop > 0 {
                        drop -= 1;
                    } else {
                        self.byte(c, &st);
                    }
                }
            }
        }
        self.flush(&st);
        self.end_para(&st);
        self.end_table();
    }

    fn unicode(&mut self, code: u32, st: &State) {
        // Characters outside the basic plane come as two surrogates.
        if (0xd800..0xdc00).contains(&code) {
            self.rgb_set = false;
            self.text = format!("\u{1}{code}");
            return;
        }
        let mut c = char::from_u32(code);
        if (0xdc00..0xe000).contains(&code) {
            let hi: Option<u32> = self.text.strip_prefix('\u{1}').and_then(|h| h.parse().ok());
            self.text.clear();
            c = hi.and_then(|hi| char::from_u32(0x10000 + ((hi - 0xd800) << 10) + (code - 0xdc00)));
        }
        if let Some(c) = c {
            self.put(c.encode_utf8(&mut [0; 4]), st);
        }
    }

    fn byte(&mut self, b: u8, st: &State) {
        if st.skip {
            return;
        }
        match st.dest {
            Dest::Colors => {
                if b == b';' {
                    self.colors_push();
                }
            }
            Dest::Fonts => {
                if b == b';' {
                    let n = std::mem::take(&mut self.font_name);
                    self.fonts.insert(self.font_id, n.trim().to_string());
                } else {
                    self.font_name.push(b as char);
                }
            }
            Dest::Picture => {
                if let Some(d) = (b as char).to_digit(16) {
                    // Hex digits are collected as nibbles, joined when the picture ends.
                    self.bytes.push(d as u8);
                }
            }
            _ => self.bytes.push(b),
        }
    }

    fn colors_push(&mut self) {
        let c = self.rgb_set.then_some(self.rgb);
        if self.colors.len() == 1 && c.is_none() && self.rgb == [0; 3] && !self.rgb_set && self.colors[0].is_none() {
            // The first entry is the automatic colour, already present.
            self.rgb = [1; 3];
            return;
        }
        self.colors.push(c);
        self.rgb = [0; 3];
        self.rgb_set = false;
    }

    fn flush(&mut self, st: &State) {
        if self.bytes.is_empty() || st.dest == Dest::Picture {
            return;
        }
        let b = std::mem::take(&mut self.bytes);
        let s = self.encoding.decode_without_bom_handling(&b).0.into_owned();
        self.put(&s, st);
    }

    fn put(&mut self, s: &str, st: &State) {
        if st.skip || st.hidden {
            return;
        }
        match st.dest {
            Dest::Text => {
                let mut style = st.style.clone();
                style.code |= st.mono;
                if style.size == self.default_size {
                    style.size = None;
                }
                if st.link.is_some() {
                    style.color = None;
                    style.underline = false;
                }
                push_text(&mut self.line, s, &style, &st.link);
            }
            Dest::Title | Dest::Author | Dest::Instr | Dest::Marker => self.text.push_str(s),
            _ => {}
        }
    }

    fn end_dest(&mut self, d: Dest, st: &mut State) {
        match d {
            Dest::Marker => self.marker = Some(std::mem::take(&mut self.text)),
            Dest::Title => self.doc.meta.title = Some(std::mem::take(&mut self.text)).filter(|t| !t.is_empty()),
            Dest::Author => self.doc.meta.author = Some(std::mem::take(&mut self.text)).filter(|t| !t.is_empty()),
            Dest::Instr => {
                let t = std::mem::take(&mut self.text);
                if let Some(u) = t.trim().strip_prefix("HYPERLINK") {
                    // The link lasts until the group of the field closes.
                    st.link = Some(Arc::from(u.trim().trim_matches('"')));
                }
            }
            Dest::Picture => {
                let nibbles = std::mem::take(&mut self.bytes);
                let mut data = std::mem::take(&mut self.pic);
                data.extend(nibbles.chunks_exact(2).map(|c| c[0] << 4 | c[1]));
                let (width, height) = std::mem::take(&mut self.pic_goal);
                if let Some(id) = self.doc.add_image(data) {
                    self.line.push(Inline::Image(ImageRef { id, width, height, alt: String::new() }));
                }
            }
            _ => {}
        }
    }

    fn end_para(&mut self, st: &State) {
        let mut inlines = std::mem::take(&mut self.line);
        let target = if st.in_table {
            &mut self.cell
        } else {
            self.end_table();
            &mut self.doc.blocks
        };
        if let Some(level) = st.outline.filter(|_| !inlines.is_empty()) {
            target.push(Block::Heading { level, inlines, fmt: st.fmt });
            return;
        }
        // A list item states its mark apart, or writes it out before a tab.
        let mut mark = self.marker.take();
        if mark.is_none()
            && st.list
            && let Some(Inline::Text { text, .. }) = inlines.first_mut()
            && let Some((m, rest)) = text.split_once('\u{2003}')
            && m.chars().count() <= 5
        {
            mark = Some(m.to_string());
            *text = rest.to_string();
        }
        let mono = |l: &[Inline]| !l.is_empty() && l.iter().all(|i| matches!(i, Inline::Text { style, .. } if style.code) || matches!(i, Inline::Break));
        if let Some(m) = mark.filter(|_| !inlines.is_empty()) {
            inlines.retain(|i| !matches!(i, Inline::Text { text, .. } if text.is_empty()));
            let digits: String = m.trim().chars().take_while(char::is_ascii_digit).collect();
            self.lists.item(target, st.fmt.indent, digits.parse().ok(), inlines);
            return;
        }
        self.lists.reset();
        if mono(&inlines) && inlines.iter().any(|i| matches!(i, Inline::Break)) {
            let text = plain(&inlines).replace('\u{a0}', " ");
            target.push(Block::Code { lang: None, text });
        } else if inlines.len() == 1 && matches!(inlines[0], Inline::Image(_)) {
            markdown::push_para(target, inlines);
        } else {
            target.push(Block::Para { inlines, fmt: st.fmt });
        }
    }

    fn end_table(&mut self) {
        if !self.table.rows.is_empty() {
            let t = std::mem::take(&mut self.table);
            self.doc.blocks.push(Block::Table(t));
        }
    }

    fn control(&mut self, w: &str, n: Option<i32>, st: &mut State, star: bool) {
        let flag = n != Some(0);
        let pts = |n: Option<i32>| n.map(|v| v as f32 / 20.0);
        match w {
            "fonttbl" => st.dest = Dest::Fonts,
            "colortbl" => st.dest = Dest::Colors,
            "stylesheet" | "header" | "footer" | "headerl" | "headerr" | "headerf" | "footerl" | "footerr" | "footerf"
            | "listtable" | "listoverridetable" | "generator" | "themedata" | "datastore" | "nonshppict" | "xmlnstbl"
            | "latentstyles" | "rsidtbl" | "falt" | "panose" | "objdata" => st.skip = true,
            "title" if !st.skip => st.dest = Dest::Title,
            "author" if !st.skip => st.dest = Dest::Author,
            "info" | "shppict" | "fldrslt" | "field" => {}
            "fldinst" => st.dest = Dest::Instr,
            "pict" => st.dest = Dest::Picture,
            "picwgoal" => self.pic_goal.0 = pts(n),
            "pichgoal" => self.pic_goal.1 = pts(n),
            "ansicpg" => {
                self.encoding = match n {
                    Some(1250) => encoding_rs::WINDOWS_1250,
                    Some(1251) => encoding_rs::WINDOWS_1251,
                    Some(1253) => encoding_rs::WINDOWS_1253,
                    Some(1254) => encoding_rs::WINDOWS_1254,
                    Some(1255) => encoding_rs::WINDOWS_1255,
                    Some(1256) => encoding_rs::WINDOWS_1256,
                    Some(932) => encoding_rs::SHIFT_JIS,
                    Some(936) => encoding_rs::GBK,
                    Some(949) => encoding_rs::EUC_KR,
                    Some(950) => encoding_rs::BIG5,
                    Some(10000) => encoding_rs::MACINTOSH,
                    _ => encoding_rs::WINDOWS_1252,
                }
            }
            "uc" => st.uc = n.unwrap_or(1).max(0) as usize,
            "red" | "green" | "blue" => {
                let k = ["red", "green", "blue"].iter().position(|c| *c == w).unwrap();
                if !self.rgb_set {
                    self.rgb = [0; 3];
                }
                self.rgb[k] = n.unwrap_or(0).clamp(0, 255) as u8;
                self.rgb_set = true;
            }
            "f" if st.dest == Dest::Fonts => self.font_id = n.unwrap_or(0),
            "f" => {
                let name = self.fonts.get(&n.unwrap_or(0)).cloned().unwrap_or_default();
                st.mono = ["Courier", "Consolas", "Menlo", "Mono", "Monaco"].iter().any(|m| name.contains(m));
            }
            "fs" => {
                let s = n.map(|v| v as f32 / 2.0);
                if self.default_size.is_none() {
                    self.default_size = s;
                    self.doc.meta.size = s;
                }
                st.style.size = s;
            }
            "b" => st.style.bold = flag,
            "i" => st.style.italic = flag,
            "ul" => st.style.underline = flag,
            "ulnone" => st.style.underline = false,
            "strike" => st.style.strike = flag,
            "v" => st.hidden = flag,
            "super" => st.style.sup = flag,
            "sub" => st.style.sub = flag,
            "nosupersub" => (st.style.sup, st.style.sub) = (false, false),
            "cf" => st.style.color = self.colors.get(n.unwrap_or(0).max(0) as usize).copied().flatten(),
            "highlight" | "chcbpat" => st.style.highlight = self.colors.get(n.unwrap_or(0).max(0) as usize).copied().flatten(),
            "plain" => {
                st.style = Style::default();
                st.mono = false;
                st.hidden = false;
            }
            "pard" => {
                st.fmt = ParaFmt::default();
                st.in_table = false;
                st.list = false;
                st.outline = None;
            }
            "outlinelevel" => st.outline = n.filter(|v| (0..6).contains(v)).map(|v| v as u8 + 1),
            "pntext" | "listtext" => st.dest = Dest::Marker,
            "ls" => st.list = n != Some(0),
            "qc" => st.fmt.align = Align::Center,
            "qr" => st.fmt.align = Align::Right,
            "qj" => st.fmt.align = Align::Justify,
            "ql" => st.fmt.align = Align::Left,
            "li" => st.fmt.indent = pts(n).unwrap_or(0.0),
            "fi" => {
                st.fmt.first = pts(n).unwrap_or(0.0);
                st.list |= st.fmt.first < 0.0;
            }
            "sb" => st.fmt.before = pts(n),
            "sa" => st.fmt.after = pts(n),
            "intbl" => st.in_table = true,
            "par" => {
                self.end_para(st);
            }
            "cell" => {
                if !self.line.is_empty() || self.cell.is_empty() {
                    let inl = std::mem::take(&mut self.line);
                    self.cell.push(Block::Para { inlines: inl, fmt: ParaFmt { align: st.fmt.align, ..Default::default() } });
                }
                self.row.push(Cell::new(std::mem::take(&mut self.cell)));
            }
            "row" => {
                if !self.row.is_empty() {
                    self.table.rows.push(std::mem::take(&mut self.row));
                }
            }
            "line" => {
                if !st.skip && st.dest == Dest::Text {
                    self.line.push(Inline::Break)
                }
            }
            "tab" if st.dest == Dest::Marker => {}
            "tab" => self.put("\u{2003}", st),
            "page" => {
                if !self.line.is_empty() {
                    self.end_para(st);
                }
                self.doc.blocks.push(Block::PageBreak);
            }
            "emdash" => self.put("—", st),
            "endash" => self.put("–", st),
            "lquote" => self.put("‘", st),
            "rquote" => self.put("’", st),
            "ldblquote" => self.put("“", st),
            "rdblquote" => self.put("”", st),
            "bullet" => self.put("•", st),
            _ if star => st.skip = true,
            _ => {}
        }
    }
}

// ---------------------------------------------------------------- writer

pub fn write(doc: &Document) -> String {
    let mut w = Writer { doc, colors: Vec::new(), width: doc.meta.page.unwrap_or_default().content_width() };
    let mut body = String::new();
    w.blocks(&doc.blocks, &mut body, 0);
    let size = (doc.meta.size.unwrap_or(11.0) * 2.0) as i32;
    let font = doc.meta.font.as_deref().unwrap_or("Calibri").replace(['{', '}', '\\', ';'], "");
    let p = doc.meta.page.unwrap_or_default();
    let tw = |v: f32| (v * 20.0) as i32;
    let mut out = format!("{{\\rtf1\\ansi\\ansicpg1252\\deff0{{\\fonttbl{{\\f0 {font};}}{{\\f1 Consolas;}}}}{{\\colortbl;");
    for [r, g, b] in &w.colors {
        out.push_str(&format!("\\red{r}\\green{g}\\blue{b};"));
    }
    out.push_str("}\n");
    if let Some(t) = doc.title() {
        out.push_str(&format!("{{\\info{{\\title {}}}}}\n", esc(&t)));
    }
    out.push_str(&format!("\\paperw{}\\paperh{}\\margl{}\\margr{}\\margt{}\\margb{}\\f0\\fs{size}\n", tw(p.width), tw(p.height), tw(p.left), tw(p.right), tw(p.top), tw(p.bottom)));
    out.push_str(&body);
    out.push('}');
    out
}

fn esc(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '\\' | '{' | '}' => {
                out.push('\\');
                out.push(c);
            }
            '\n' => out.push_str("\\line "),
            '\u{2003}' | '\t' => out.push_str("\\tab "),
            '\u{a0}' => out.push_str("\\~"),
            c if c.is_ascii() && !c.is_control() => out.push(c),
            c if c.is_control() => {}
            c => {
                for u in c.encode_utf16(&mut [0; 2]) {
                    out.push_str(&format!("\\u{}?", *u as i16));
                }
            }
        }
    }
    out
}

struct Writer<'a> {
    doc: &'a Document,
    colors: Vec<[u8; 3]>,
    width: f32,
}

impl Writer<'_> {
    fn color(&mut self, c: [u8; 3]) -> usize {
        match self.colors.iter().position(|x| *x == c) {
            Some(i) => i + 1,
            None => {
                self.colors.push(c);
                self.colors.len()
            }
        }
    }

    fn inlines(&mut self, list: &[Inline]) -> String {
        let mut out = String::new();
        for i in list {
            match i {
                Inline::Text { text, style, link } => {
                    let mut p = String::new();
                    for (on, k) in [(style.bold, "\\b"), (style.italic, "\\i"), (style.underline || link.is_some(), "\\ul"), (style.strike, "\\strike"), (style.sup, "\\super"), (style.sub, "\\sub"), (style.code, "\\f1")] {
                        if on {
                            p.push_str(k);
                        }
                    }
                    if let Some(s) = style.size {
                        p.push_str(&format!("\\fs{}", (s * 2.0) as i32));
                    }
                    if let Some(c) = style.color.or(link.is_some().then_some([5, 99, 193])) {
                        p.push_str(&format!("\\cf{}", self.color(c)));
                    }
                    if let Some(c) = style.highlight {
                        let c = self.color(c);
                        p.push_str(&format!("\\highlight{c}\\chcbpat{c}"));
                    }
                    let mut s = esc(text);
                    if !p.is_empty() {
                        s = format!("{{{p} {s}}}");
                    }
                    if let Some(l) = link.as_deref().filter(|l| html_write::safe_link(l)) {
                        s = format!("{{\\field{{\\*\\fldinst HYPERLINK \"{}\"}}{{\\fldrslt {s}}}}}", esc(l));
                    }
                    out.push_str(&s);
                }
                Inline::Break => out.push_str("\\line "),
                Inline::Image(r) => out.push_str(&self.image(r)),
                Inline::Note(n) => {
                    let b = self.inlines(n);
                    out.push_str(&format!("{{\\super\\chftn}}{{\\footnote\\pard\\plain\\fs18{{\\super\\chftn}} {b}}}"));
                }
                Inline::PageNumber | Inline::PageCount => {}
            }
        }
        out
    }

    fn image(&self, r: &ImageRef) -> String {
        let p = &self.doc.images[r.id];
        // RTF only knows PNG and JPEG.
        let png;
        let (kind, data): (&str, &[u8]) = match p.ext {
            "jpg" => ("jpegblip", &p.data),
            "png" => ("pngblip", &p.data),
            _ => {
                let mut c = std::io::Cursor::new(Vec::new());
                let ok = image::load_from_memory(&p.data).is_ok_and(|i| i.write_to(&mut c, image::ImageFormat::Png).is_ok());
                if !ok {
                    return String::new();
                }
                png = c.into_inner();
                ("pngblip", &png)
            }
        };
        let (nw, nh) = p.points();
        let mut w = r.width.unwrap_or(nw);
        let mut h = r.height.filter(|_| r.width.is_some()).unwrap_or(w * nh / nw);
        if w > self.width {
            h *= self.width / w;
            w = self.width;
        }
        let mut s = format!("{{\\pict\\{kind}\\picw{}\\pich{}\\picwgoal{}\\pichgoal{}\n", p.width, p.height, (w * 20.0) as i32, (h * 20.0) as i32);
        s.reserve(data.len() * 2 + data.len() / 32);
        const HEX: &[u8; 16] = b"0123456789abcdef";
        for (i, b) in data.iter().enumerate() {
            if i > 0 && i % 64 == 0 {
                s.push('\n');
            }
            s.push(HEX[(b >> 4) as usize] as char);
            s.push(HEX[(b & 15) as usize] as char);
        }
        s.push('}');
        s
    }

    fn para(&mut self, inlines: &[Inline], fmt: &ParaFmt, extra: &str, lead: &str, out: &mut String) {
        let mut p = String::from("{\\pard\\plain\\f0");
        p.push_str(&format!("\\fs{}", (self.doc.meta.size.unwrap_or(11.0) * 2.0) as i32));
        if mostly_rtl(&plain(inlines)) {
            p.push_str("\\rtlpar");
            if matches!(fmt.align, Align::Auto | Align::Left) {
                p.push_str("\\qr");
            }
        }
        p.push_str(match fmt.align {
            Align::Center => "\\qc",
            Align::Right => "\\qr",
            Align::Justify => "\\qj",
            _ => "",
        });
        let tw = |v: f32| (v * 20.0) as i32;
        p.push_str(&format!("\\sa{}", tw(fmt.after.unwrap_or(7.0))));
        if let Some(b) = fmt.before {
            p.push_str(&format!("\\sb{}", tw(b)));
        }
        if fmt.indent.abs() > 0.5 {
            p.push_str(&format!("\\li{}", tw(fmt.indent)));
        }
        if fmt.first.abs() > 0.5 {
            p.push_str(&format!("\\fi{}", tw(fmt.first)));
        }
        let s = self.inlines(inlines);
        out.push_str(&format!("{p}{extra} {lead}{s}\\par}}\n"));
    }

    fn blocks(&mut self, list: &[Block], out: &mut String, depth: usize) {
        let base = self.doc.meta.size.unwrap_or(11.0);
        for b in list {
            match b {
                Block::Heading { level, inlines, fmt } => {
                    let k = [2.0, 1.55, 1.27, 1.1, 1.0, 1.0][(*level).clamp(1, 6) as usize - 1];
                    let extra = format!("\\outlinelevel{}\\keepn\\sb240\\b\\fs{}", level.clamp(&1, &6) - 1, (base * k * 2.0) as i32);
                    self.para(inlines, &ParaFmt { before: None, ..*fmt }, &extra, "", out);
                }
                Block::Para { inlines, fmt } => self.para(inlines, fmt, "", "", out),
                Block::Code { text, .. } => {
                    let s = esc(text.trim_end()).replace("\\line ", "\\line\n");
                    out.push_str(&format!("{{\\pard\\plain\\f1\\fs{}\\sa140 {s}\\par}}\n", (base * 1.7) as i32));
                }
                Block::Quote(b) => {
                    let mut b = b.clone();
                    for b in &mut b {
                        if let Block::Para { fmt, .. } = b {
                            fmt.indent += 24.0;
                        }
                    }
                    self.blocks(&b, out, depth);
                }
                Block::List { start, items } => {
                    for (i, item) in items.iter().enumerate() {
                        let mark = match start {
                            Some(s) => format!("{}.", s + i as u64),
                            None => "\\bullet".into(),
                        };
                        let indent = 18.0 * (depth as f32 + 1.0);
                        let mut first = true;
                        for b in item {
                            match b {
                                Block::Para { inlines, .. } => {
                                    let f = ParaFmt { indent, first: if first { -18.0 } else { 0.0 }, after: Some(3.0), ..Default::default() };
                                    let lead = if first { format!("{mark}\\tab ") } else { String::new() };
                                    self.para(inlines, &f, "", &lead, out);
                                    first = false;
                                }
                                other => self.blocks(std::slice::from_ref(other), out, depth + 1),
                            }
                        }
                    }
                }
                Block::Table(t) => self.table(t, out),
                Block::Image(r) => {
                    let i = Inline::Image(r.clone());
                    self.para(&[i], &ParaFmt::default(), "", "", out);
                }
                Block::Rule => out.push_str("{\\pard\\brdrb\\brdrs\\brdrw10\\brsp20\\sa140\\par}\n"),
                Block::PageBreak => out.push_str("\\page\n"),
            }
        }
    }

    fn table(&mut self, t: &Table, out: &mut String) {
        let cols = t.columns().max(1);
        let total: f32 = t.widths.iter().sum();
        let share = |i: usize| if t.widths.len() == cols && total > 0.0 { t.widths[i] / total } else { 1.0 / cols as f32 };
        for (y, row) in t.rows.iter().enumerate() {
            out.push_str("\\trowd\\trgaph80");
            if t.header && y == 0 {
                out.push_str("\\trhdr");
            }
            let (mut x, mut right) = (0, 0.0);
            for c in row {
                for _ in 0..c.colspan.max(1) {
                    right += if x < cols { share(x) } else { 0.0 };
                    x += 1;
                }
                if !t.borderless {
                    for s in ["t", "l", "b", "r"] {
                        out.push_str(&format!("\\clbrdr{s}\\brdrs\\brdrw10"));
                    }
                }
                if let Some(f) = c.fill {
                    out.push_str(&format!("\\clcbpat{}", self.color(f)));
                }
                out.push_str(&format!("\\cellx{}", (right * self.width * 20.0) as i32));
            }
            out.push('\n');
            for c in row {
                let mut parts = Vec::new();
                for b in &c.blocks {
                    parts.push(match b {
                        Block::Para { inlines, .. } | Block::Heading { inlines, .. } => self.inlines(inlines),
                        other => esc(&plain_blocks(std::slice::from_ref(other))),
                    });
                }
                let bold = if t.header && y == 0 { "\\b" } else { "" };
                let q = match c.align {
                    Align::Center => "\\qc",
                    Align::Right => "\\qr",
                    _ => "",
                };
                out.push_str(&format!("\\pard\\plain\\intbl\\f0\\fs{}{q}{bold} {}\\cell\n", (self.doc.meta.size.unwrap_or(11.0) * 2.0) as i32, parts.join("\\par ")));
            }
            out.push_str("\\row\n");
        }
        out.push_str("\\pard\\par\n");
    }
}
