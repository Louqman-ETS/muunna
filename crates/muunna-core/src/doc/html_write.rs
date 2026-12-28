//! Standalone HTML: one file, pictures included, readable in light and dark mode.

use super::*;
use xml::escape;

const CSS: &str = "body{font:16px/1.6 system-ui,-apple-system,'Segoe UI',sans-serif;max-width:46rem;margin:2.5rem auto;padding:0 1.25rem;color-scheme:light dark}\
h1,h2,h3,h4{line-height:1.25;margin:1.6em 0 .5em}img{max-width:100%;height:auto}\
pre{padding:1em;overflow:auto;border-radius:8px;background:#8881}code{font:.9em ui-monospace,Menlo,Consolas,monospace}\
blockquote{margin:1em 0;padding-left:1em;border-left:3px solid #8886}\
table{border-collapse:collapse;margin:1em 0}td,th{border:1px solid #8886;padding:.4em .7em;vertical-align:top;text-align:start}\
td p,th p,li p{margin:.2em 0}hr{border:0;border-top:1px solid #8886;margin:2em 0}";

pub fn write(doc: &Document) -> String {
    let title = escape(doc.title().as_deref().unwrap_or("Document"));
    let dir = if doc.rtl() { " dir=\"rtl\"" } else { "" };
    let mut out = String::new();
    out.push_str(&format!(
        "<!doctype html>\n<html lang=\"{}\"{dir}>\n<head>\n<meta charset=\"utf-8\">\n<meta name=\"viewport\" content=\"width=device-width\">\n<title>{title}</title>\n",
        doc.lang()
    ));
    if let Some(a) = &doc.meta.author {
        out.push_str(&format!("<meta name=\"author\" content=\"{}\">\n", escape(a)));
    }
    out.push_str(&format!("<style>{CSS}</style>\n</head>\n<body>\n"));
    let mut w = Html {
        src: &|id| {
            let p = &doc.images[id];
            format!("data:{};base64,{}", p.mime(), html_read::base64_encode(&p.data))
        },
        notes: Vec::new(),
        rtl: doc.rtl(),
    };
    w.blocks(&doc.blocks, &mut out);
    w.end_notes(&mut out);
    out.push_str("</body>\n</html>\n");
    out
}

/// Produces well-formed XHTML fragments, shared with the EPUB writer.
pub struct Html<'a> {
    pub src: &'a dyn Fn(usize) -> String,
    pub notes: Vec<String>,
    pub rtl: bool,
}

fn css(style: &Style) -> String {
    let mut s = String::new();
    if let Some([r, g, b]) = style.color.filter(|c| *c != [0, 0, 0]) {
        s.push_str(&format!("color:#{r:02x}{g:02x}{b:02x};"));
    }
    if let Some([r, g, b]) = style.highlight {
        s.push_str(&format!("background:#{r:02x}{g:02x}{b:02x};"));
    }
    s
}

impl Html<'_> {
    fn image(&self, r: &ImageRef) -> String {
        let mut dim = String::new();
        if let Some(w) = r.width {
            dim = format!(" width=\"{}\"", (w / 0.75).round());
        }
        format!("<img src=\"{}\" alt=\"{}\"{dim}/>", (self.src)(r.id), escape(&r.alt))
    }

    pub fn inlines(&mut self, list: &[Inline]) -> String {
        let mut out = String::new();
        for i in list {
            match i {
                Inline::Text { text, style, link } => {
                    let mut s = escape(text);
                    for (on, tag) in [
                        (style.code, "code"),
                        (style.sup, "sup"),
                        (style.sub, "sub"),
                        (style.strike, "s"),
                        (style.underline && link.is_none(), "u"),
                        (style.italic, "em"),
                        (style.bold, "strong"),
                    ] {
                        if on {
                            s = format!("<{tag}>{s}</{tag}>");
                        }
                    }
                    let c = css(style);
                    if !c.is_empty() {
                        s = format!("<span style=\"{c}\">{s}</span>");
                    }
                    if let Some(l) = link.as_deref().filter(|l| safe_link(l)) {
                        s = format!("<a href=\"{}\">{s}</a>", escape(l));
                    }
                    out.push_str(&s);
                }
                Inline::Break => out.push_str("<br/>"),
                Inline::Image(r) => out.push_str(&self.image(r)),
                Inline::Note(n) => {
                    let body = self.inlines(n);
                    self.notes.push(body);
                    let k = self.notes.len();
                    out.push_str(&format!("<sup id=\"ref{k}\"><a href=\"#note{k}\">{k}</a></sup>"));
                }
                Inline::PageNumber | Inline::PageCount => {}
            }
        }
        out
    }

    fn attrs(&self, fmt: &ParaFmt, inlines: &[Inline]) -> String {
        let mut css = String::new();
        match fmt.align {
            Align::Center => css.push_str("text-align:center;"),
            Align::Right => css.push_str("text-align:right;"),
            Align::Justify => css.push_str("text-align:justify;"),
            Align::Auto | Align::Left => {}
        }
        if fmt.indent > 1.0 {
            css.push_str(&format!("margin-inline-start:{:.0}pt;", fmt.indent));
        }
        let mut s = if css.is_empty() { String::new() } else { format!(" style=\"{css}\"") };
        let text = plain(inlines);
        if mostly_rtl(&text) != self.rtl && text.chars().any(char::is_alphabetic) {
            s.push_str(if self.rtl { " dir=\"ltr\"" } else { " dir=\"rtl\"" });
        }
        s
    }

    pub fn blocks(&mut self, list: &[Block], out: &mut String) {
        for b in list {
            match b {
                Block::Heading { level, inlines, fmt } => {
                    let l = (*level).clamp(1, 6);
                    let a = self.attrs(fmt, inlines);
                    out.push_str(&format!("<h{l}{a}>{}</h{l}>\n", self.inlines(inlines)));
                }
                Block::Para { inlines, fmt } => {
                    let a = self.attrs(fmt, inlines);
                    out.push_str(&format!("<p{a}>{}</p>\n", self.inlines(inlines)));
                }
                Block::Code { lang, text } => {
                    let class = lang.as_ref().map(|l| format!(" class=\"language-{}\"", escape(l))).unwrap_or_default();
                    out.push_str(&format!("<pre dir=\"ltr\"><code{class}>{}</code></pre>\n", escape(text)));
                }
                Block::Quote(b) => {
                    out.push_str("<blockquote>\n");
                    self.blocks(b, out);
                    out.push_str("</blockquote>\n");
                }
                Block::List { start, items } => {
                    let tag = if start.is_some() { "ol" } else { "ul" };
                    match start {
                        Some(s) if *s != 1 => out.push_str(&format!("<ol start=\"{s}\">\n")),
                        _ => out.push_str(&format!("<{tag}>\n")),
                    }
                    for item in items {
                        out.push_str("<li>");
                        match item.as_slice() {
                            [Block::Para { inlines, .. }, rest @ ..] if rest.iter().all(|b| matches!(b, Block::List { .. })) => {
                                let s = self.inlines(inlines);
                                out.push_str(&s);
                                self.blocks(rest, out);
                            }
                            all => self.blocks(all, out),
                        }
                        out.push_str("</li>\n");
                    }
                    out.push_str(&format!("</{tag}>\n"));
                }
                Block::Table(t) => {
                    out.push_str("<table>\n");
                    for (y, row) in t.rows.iter().enumerate() {
                        out.push_str("<tr>");
                        for c in row {
                            let tag = if t.header && y == 0 { "th" } else { "td" };
                            let mut a = String::new();
                            if c.colspan > 1 {
                                a.push_str(&format!(" colspan=\"{}\"", c.colspan));
                            }
                            if c.rowspan > 1 {
                                a.push_str(&format!(" rowspan=\"{}\"", c.rowspan));
                            }
                            let mut css = String::new();
                            if let Some([r, g, b]) = c.fill {
                                css.push_str(&format!("background:#{r:02x}{g:02x}{b:02x};"));
                            }
                            match c.alignment() {
                                Align::Center => css.push_str("text-align:center;"),
                                Align::Right => css.push_str("text-align:right;"),
                                _ => {}
                            }
                            if !css.is_empty() {
                                a.push_str(&format!(" style=\"{css}\""));
                            }
                            out.push_str(&format!("<{tag}{a}>"));
                            match c.blocks.as_slice() {
                                [Block::Para { inlines, .. }] => {
                                    let s = self.inlines(inlines);
                                    out.push_str(&s);
                                }
                                all => self.blocks(all, out),
                            }
                            out.push_str(&format!("</{tag}>"));
                        }
                        out.push_str("</tr>\n");
                    }
                    out.push_str("</table>\n");
                }
                Block::Image(r) => out.push_str(&format!("<p>{}</p>\n", self.image(r))),
                Block::Rule => out.push_str("<hr/>\n"),
                Block::PageBreak => {}
            }
        }
    }

    pub fn end_notes(&mut self, out: &mut String) {
        if self.notes.is_empty() {
            return;
        }
        out.push_str("<hr/>\n<ol>\n");
        for (i, n) in std::mem::take(&mut self.notes).iter().enumerate() {
            let k = i + 1;
            out.push_str(&format!("<li id=\"note{k}\">{n} <a href=\"#ref{k}\">↩</a></li>\n"));
        }
        out.push_str("</ol>\n");
    }
}

/// `javascript:` and friends must not survive a conversion.
pub fn safe_link(l: &str) -> bool {
    let l = l.trim().to_ascii_lowercase();
    match l.split_once(':') {
        Some((scheme, _)) if !scheme.contains(['/', '?', '#']) => {
            matches!(scheme, "http" | "https" | "mailto" | "tel" | "ftp")
        }
        _ => true,
    }
}
