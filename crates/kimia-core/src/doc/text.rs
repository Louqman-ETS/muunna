//! Plain text, and character set detection for every text based format.

use super::*;

/// Decodes UTF-8, UTF-16 with a mark, and falls back to Windows-1252.
pub fn decode(bytes: &[u8]) -> String {
    if let Some((enc, skip)) = encoding_rs::Encoding::for_bom(bytes) {
        return enc.decode_without_bom_handling(&bytes[skip..]).0.into_owned();
    }
    match std::str::from_utf8(bytes) {
        Ok(s) => s.to_string(),
        Err(_) => encoding_rs::WINDOWS_1252.decode(bytes).0.into_owned(),
    }
}

/// Blank lines separate paragraphs; single line ends are kept.
pub fn read(text: &str) -> Document {
    let mut doc = Document::default();
    let text = text.replace("\r\n", "\n").replace('\r', "\n");
    for para in text.split("\n\n") {
        let para = para.trim_matches('\n');
        if para.trim().is_empty() {
            continue;
        }
        let mut inlines = Vec::new();
        for (i, line) in para.split('\n').enumerate() {
            if i > 0 {
                inlines.push(Inline::Break);
            }
            let line = line.replace('\u{c}', "").replace('\t', "    ");
            // Leading spaces carry layout in plain text.
            let body = line.trim_start_matches(' ');
            let pad = "\u{a0}".repeat(line.len() - body.len());
            push_text(&mut inlines, &(pad + body.trim_end()), &Style::default(), &None);
        }
        doc.blocks.push(Block::para(inlines));
    }
    doc
}

pub fn write(doc: &Document) -> String {
    let mut out = String::new();
    blocks(&doc.blocks, "", &mut out);
    while out.ends_with("\n\n") {
        out.pop();
    }
    out
}

fn blocks(list: &[Block], indent: &str, out: &mut String) {
    for b in list {
        match b {
            Block::Heading { inlines, .. } | Block::Para { inlines, .. } => {
                let s = plain(inlines).replace('\u{a0}', " ");
                if !s.trim().is_empty() {
                    for l in s.trim_end().split('\n') {
                        out.push_str(indent);
                        out.push_str(l.trim_end());
                        out.push('\n');
                    }
                    out.push('\n');
                }
            }
            Block::Code { text, .. } => {
                for l in text.trim_end().lines() {
                    out.push_str(indent);
                    out.push_str("    ");
                    out.push_str(l);
                    out.push('\n');
                }
                out.push('\n');
            }
            Block::Quote(b) => blocks(b, &format!("{indent}> "), out),
            Block::List { start, items } => {
                for (i, item) in items.iter().enumerate() {
                    let mark = match start {
                        Some(s) => format!("{}. ", s + i as u64),
                        None => "- ".to_string(),
                    };
                    let mut body = String::new();
                    blocks(item, "", &mut body);
                    let body = body.trim_end().replace("\n\n", "\n");
                    for (j, l) in body.split('\n').enumerate() {
                        out.push_str(indent);
                        out.push_str(&if j == 0 { mark.clone() } else { " ".repeat(mark.len()) });
                        out.push_str(l);
                        out.push('\n');
                    }
                }
                out.push('\n');
            }
            Block::Table(t) => {
                let grid = t.grid();
                let cols = t.columns();
                let clean = |s: &str| s.replace('\n', " ");
                let widths: Vec<usize> = (0..cols)
                    .map(|c| {
                        grid.iter().filter_map(|r| r.get(c)).map(|s| s.chars().count()).max().unwrap_or(0).min(60)
                    })
                    .collect();
                for row in &grid {
                    let line: Vec<String> =
                        row.iter().zip(&widths).map(|(s, w)| format!("{:w$}", clean(s), w = *w)).collect();
                    out.push_str(indent);
                    out.push_str(line.join("  ").trim_end());
                    out.push('\n');
                }
                out.push('\n');
            }
            Block::Image(r) if !r.alt.is_empty() => {
                out.push_str(&format!("{indent}[{}]\n\n", r.alt));
            }
            Block::Rule => out.push_str(&format!("{indent}{}\n\n", "-".repeat(40))),
            Block::Image(_) | Block::PageBreak => {}
        }
    }
}
