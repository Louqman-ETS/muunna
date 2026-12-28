//! Word (.docx) writer. Uses Word's own heading, list and quote styles so the result stays editable.

use super::*;
use crate::Result;
use html_write::safe_link;
use xml::{PackageWriter, escape};

const W: &str = "xmlns:w=\"http://schemas.openxmlformats.org/wordprocessingml/2006/main\" xmlns:r=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships\" xmlns:wp=\"http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing\" xmlns:a=\"http://schemas.openxmlformats.org/drawingml/2006/main\" xmlns:pic=\"http://schemas.openxmlformats.org/drawingml/2006/picture\"";
const REL: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";

struct Writer<'a> {
    doc: &'a Document,
    links: Vec<String>,
    notes: Vec<String>,
    /// Start values of the ordered lists; each gets its own numbering.
    ordered: Vec<u64>,
    drawings: usize,
    width: f32,
    rtl: bool,
}

pub fn write(doc: &Document) -> Result<Vec<u8>> {
    let page = doc.meta.page.unwrap_or(Page { top: 72.0, right: 72.0, bottom: 72.0, left: 72.0, ..Page::default() });
    let mut w = Writer {
        doc,
        links: Vec::new(),
        notes: Vec::new(),
        ordered: Vec::new(),
        drawings: 0,
        width: page.content_width(),
        rtl: doc.rtl(),
    };
    let mut body = String::new();
    w.blocks(&doc.blocks, &mut body, 0);
    let header = w.part(&doc.meta.header, "hdr");
    let footer = w.part(&doc.meta.footer, "ftr");

    let tw = |v: f32| (v * 20.0).round() as i32;
    let mut sect = String::new();
    if header.is_some() {
        sect.push_str("<w:headerReference w:type=\"default\" r:id=\"rHeader\"/>");
    }
    if footer.is_some() {
        sect.push_str("<w:footerReference w:type=\"default\" r:id=\"rFooter\"/>");
    }
    let orient = if page.width > page.height { " w:orient=\"landscape\"" } else { "" };
    sect.push_str(&format!(
        "<w:pgSz w:w=\"{}\" w:h=\"{}\"{orient}/><w:pgMar w:top=\"{}\" w:right=\"{}\" w:bottom=\"{}\" w:left=\"{}\" w:header=\"708\" w:footer=\"708\" w:gutter=\"0\"/>",
        tw(page.width), tw(page.height), tw(page.top), tw(page.right), tw(page.bottom), tw(page.left)
    ));

    let mut pkg = PackageWriter::new();
    let mut types = String::from("<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<Types xmlns=\"http://schemas.openxmlformats.org/package/2006/content-types\"><Default Extension=\"rels\" ContentType=\"application/vnd.openxmlformats-package.relationships+xml\"/><Default Extension=\"xml\" ContentType=\"application/xml\"/><Default Extension=\"png\" ContentType=\"image/png\"/><Default Extension=\"jpg\" ContentType=\"image/jpeg\"/><Default Extension=\"gif\" ContentType=\"image/gif\"/>");
    let wml = "application/vnd.openxmlformats-officedocument.wordprocessingml";
    for (part, kind) in [("document", "document.main"), ("styles", "styles"), ("numbering", "numbering"), ("footnotes", "footnotes"), ("settings", "settings")] {
        types.push_str(&format!("<Override PartName=\"/word/{part}.xml\" ContentType=\"{wml}.{kind}+xml\"/>"));
    }
    if header.is_some() {
        types.push_str(&format!("<Override PartName=\"/word/header1.xml\" ContentType=\"{wml}.header+xml\"/>"));
    }
    if footer.is_some() {
        types.push_str(&format!("<Override PartName=\"/word/footer1.xml\" ContentType=\"{wml}.footer+xml\"/>"));
    }
    types.push_str("<Override PartName=\"/docProps/core.xml\" ContentType=\"application/vnd.openxmlformats-package.core-properties+xml\"/></Types>");
    pkg.add("[Content_Types].xml", types.as_bytes())?;
    pkg.add("_rels/.rels", format!("<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\"><Relationship Id=\"rId1\" Type=\"{REL}/officeDocument\" Target=\"word/document.xml\"/><Relationship Id=\"rId2\" Type=\"http://schemas.openxmlformats.org/package/2006/relationships/metadata/core-properties\" Target=\"docProps/core.xml\"/></Relationships>").as_bytes())?;
    let now = epub::now_iso();
    pkg.add("docProps/core.xml", format!("<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<cp:coreProperties xmlns:cp=\"http://schemas.openxmlformats.org/package/2006/metadata/core-properties\" xmlns:dc=\"http://purl.org/dc/elements/1.1/\" xmlns:dcterms=\"http://purl.org/dc/terms/\" xmlns:xsi=\"http://www.w3.org/2001/XMLSchema-instance\"><dc:title>{}</dc:title><dc:creator>{}</dc:creator><dcterms:created xsi:type=\"dcterms:W3CDTF\">{now}</dcterms:created></cp:coreProperties>",
        escape(&doc.title().unwrap_or_default()), escape(doc.meta.author.as_deref().unwrap_or(""))).as_bytes())?;

    let mut rels = String::new();
    for part in ["styles", "numbering", "footnotes", "settings"] {
        rels.push_str(&format!("<Relationship Id=\"r{part}\" Type=\"{REL}/{part}\" Target=\"{part}.xml\"/>"));
    }
    let mut shared = String::new();
    for (i, p) in doc.images.iter().enumerate() {
        shared.push_str(&format!("<Relationship Id=\"rImg{i}\" Type=\"{REL}/image\" Target=\"media/image{}.{}\"/>", i + 1, p.ext));
        pkg.add(&format!("word/media/image{}.{}", i + 1, p.ext), &p.data)?;
    }
    for (i, l) in w.links.iter().enumerate() {
        shared.push_str(&format!("<Relationship Id=\"rLink{i}\" Type=\"{REL}/hyperlink\" Target=\"{}\" TargetMode=\"External\"/>", escape(l)));
    }
    rels.push_str(&shared);
    let wrap = |r: &str| format!("<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">{r}</Relationships>");
    for (part, kind, id, name) in [(&header, "header", "rHeader", "header1"), (&footer, "footer", "rFooter", "footer1")] {
        if let Some(xml) = part {
            rels.push_str(&format!("<Relationship Id=\"{id}\" Type=\"{REL}/{kind}\" Target=\"{name}.xml\"/>"));
            pkg.add(&format!("word/{name}.xml"), xml.as_bytes())?;
            pkg.add(&format!("word/_rels/{name}.xml.rels"), wrap(&shared).as_bytes())?;
        }
    }
    pkg.add("word/_rels/document.xml.rels", wrap(&rels).as_bytes())?;
    pkg.add("word/_rels/footnotes.xml.rels", wrap(&shared).as_bytes())?;

    let mut notes = format!("<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<w:footnotes {W}><w:footnote w:type=\"separator\" w:id=\"-1\"><w:p><w:r><w:separator/></w:r></w:p></w:footnote><w:footnote w:type=\"continuationSeparator\" w:id=\"0\"><w:p><w:r><w:continuationSeparator/></w:r></w:p></w:footnote>");
    for (i, n) in w.notes.iter().enumerate() {
        notes.push_str(&format!("<w:footnote w:id=\"{}\"><w:p><w:pPr><w:pStyle w:val=\"FootnoteText\"/></w:pPr><w:r><w:rPr><w:vertAlign w:val=\"superscript\"/></w:rPr><w:footnoteRef/></w:r><w:r><w:t xml:space=\"preserve\"> </w:t></w:r>{n}</w:p></w:footnote>", i + 1));
    }
    notes.push_str("</w:footnotes>");
    pkg.add("word/footnotes.xml", notes.as_bytes())?;
    pkg.add("word/settings.xml", format!("<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<w:settings {W}><w:defaultTabStop w:val=\"720\"/><w:footnotePr><w:footnote w:id=\"-1\"/><w:footnote w:id=\"0\"/></w:footnotePr><w:compat><w:compatSetting w:name=\"compatibilityMode\" w:uri=\"http://schemas.microsoft.com/office/word\" w:val=\"15\"/></w:compat></w:settings>").as_bytes())?;
    pkg.add("word/numbering.xml", numbering(&w.ordered).as_bytes())?;
    pkg.add("word/styles.xml", styles(doc).as_bytes())?;
    pkg.add("word/document.xml", format!("<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<w:document {W}><w:body>{body}<w:sectPr>{sect}</w:sectPr></w:body></w:document>").as_bytes())?;
    pkg.finish()
}

fn numbering(ordered: &[u64]) -> String {
    let mut s = format!("<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<w:numbering {W}>");
    for (id, bullet) in [(0, true), (1, false)] {
        s.push_str(&format!("<w:abstractNum w:abstractNumId=\"{id}\"><w:multiLevelType w:val=\"hybridMultilevel\"/>"));
        for l in 0..9 {
            let (fmt, text) = if bullet {
                ("bullet", ["•", "◦", "▪"][l % 3].to_string())
            } else {
                ("decimal", format!("%{}.", l + 1))
            };
            let left = 720 + 360 * l;
            s.push_str(&format!("<w:lvl w:ilvl=\"{l}\"><w:start w:val=\"1\"/><w:numFmt w:val=\"{fmt}\"/><w:lvlText w:val=\"{text}\"/><w:lvlJc w:val=\"left\"/><w:pPr><w:ind w:left=\"{left}\" w:hanging=\"360\"/></w:pPr></w:lvl>"));
        }
        s.push_str("</w:abstractNum>");
    }
    s.push_str("<w:num w:numId=\"1\"><w:abstractNumId w:val=\"0\"/></w:num>");
    for (i, start) in ordered.iter().enumerate() {
        s.push_str(&format!("<w:num w:numId=\"{}\"><w:abstractNumId w:val=\"1\"/>", i + 2));
        for l in 0..9 {
            s.push_str(&format!("<w:lvlOverride w:ilvl=\"{l}\"><w:startOverride w:val=\"{start}\"/></w:lvlOverride>"));
        }
        s.push_str("</w:num>");
    }
    s.push_str("</w:numbering>");
    s
}

fn styles(doc: &Document) -> String {
    let font = escape(doc.meta.font.as_deref().unwrap_or("Calibri"));
    let size = (doc.meta.size.unwrap_or(11.0) * 2.0).round() as i32;
    let lang = doc.lang();
    let mut s = format!("<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<w:styles {W}><w:docDefaults><w:rPrDefault><w:rPr><w:rFonts w:ascii=\"{font}\" w:hAnsi=\"{font}\" w:cs=\"Arial\" w:eastAsia=\"{font}\"/><w:sz w:val=\"{size}\"/><w:szCs w:val=\"{size}\"/><w:lang w:val=\"{lang}\"/></w:rPr></w:rPrDefault><w:pPrDefault><w:pPr><w:spacing w:after=\"140\" w:line=\"269\" w:lineRule=\"auto\"/></w:pPr></w:pPrDefault></w:docDefaults><w:style w:type=\"paragraph\" w:default=\"1\" w:styleId=\"Normal\"><w:name w:val=\"Normal\"/><w:qFormat/></w:style>");
    for (i, k) in [2.0f32, 1.55, 1.27, 1.1, 1.0, 1.0].iter().enumerate() {
        let n = i + 1;
        let sz = (size as f32 * k).round() as i32;
        s.push_str(&format!("<w:style w:type=\"paragraph\" w:styleId=\"Heading{n}\"><w:name w:val=\"heading {n}\"/><w:basedOn w:val=\"Normal\"/><w:next w:val=\"Normal\"/><w:qFormat/><w:pPr><w:keepNext/><w:keepLines/><w:spacing w:before=\"{}\" w:after=\"100\"/><w:outlineLvl w:val=\"{i}\"/></w:pPr><w:rPr><w:b/><w:sz w:val=\"{sz}\"/><w:szCs w:val=\"{sz}\"/></w:rPr></w:style>", if i == 0 { 360 } else { 260 }));
    }
    let small = size - 3;
    s.push_str(&format!("<w:style w:type=\"paragraph\" w:styleId=\"Quote\"><w:name w:val=\"Quote\"/><w:basedOn w:val=\"Normal\"/><w:qFormat/><w:pPr><w:pBdr><w:left w:val=\"single\" w:sz=\"18\" w:space=\"10\" w:color=\"BBBBBB\"/></w:pBdr><w:ind w:left=\"400\"/></w:pPr><w:rPr><w:color w:val=\"555555\"/></w:rPr></w:style><w:style w:type=\"paragraph\" w:styleId=\"SourceCode\"><w:name w:val=\"Source Code\"/><w:basedOn w:val=\"Normal\"/><w:pPr><w:shd w:val=\"clear\" w:color=\"auto\" w:fill=\"F4F4F5\"/><w:spacing w:after=\"0\" w:line=\"240\" w:lineRule=\"auto\"/></w:pPr><w:rPr><w:rFonts w:ascii=\"Consolas\" w:hAnsi=\"Consolas\" w:cs=\"Consolas\"/><w:noProof/><w:sz w:val=\"{small}\"/><w:szCs w:val=\"{small}\"/></w:rPr></w:style><w:style w:type=\"paragraph\" w:styleId=\"FootnoteText\"><w:name w:val=\"footnote text\"/><w:basedOn w:val=\"Normal\"/><w:pPr><w:spacing w:after=\"0\"/></w:pPr><w:rPr><w:sz w:val=\"{small}\"/></w:rPr></w:style><w:style w:type=\"character\" w:styleId=\"Hyperlink\"><w:name w:val=\"Hyperlink\"/><w:rPr><w:color w:val=\"0563C1\"/><w:u w:val=\"single\"/></w:rPr></w:style></w:styles>"));
    s
}

impl Writer<'_> {
    fn part(&mut self, blocks: &[Block], tag: &str) -> Option<String> {
        if blocks.is_empty() {
            return None;
        }
        let mut s = String::new();
        self.blocks(blocks, &mut s, 0);
        Some(format!("<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<w:{tag} {W}>{s}</w:{tag}>"))
    }

    fn run_props(&self, s: &Style, link: bool, rtl: bool) -> String {
        let mut p = String::new();
        // The order of these elements is fixed by the format.
        if link {
            p.push_str("<w:rStyle w:val=\"Hyperlink\"/>");
        }
        if s.code {
            p.push_str("<w:rFonts w:ascii=\"Consolas\" w:hAnsi=\"Consolas\" w:cs=\"Consolas\"/>");
        } else if let Some(f) = &s.font {
            let f = escape(f);
            p.push_str(&format!("<w:rFonts w:ascii=\"{f}\" w:hAnsi=\"{f}\" w:cs=\"{f}\"/>"));
        }
        if s.bold {
            p.push_str("<w:b/><w:bCs/>");
        }
        if s.italic {
            p.push_str("<w:i/><w:iCs/>");
        }
        if s.strike {
            p.push_str("<w:strike/>");
        }
        if let Some([r, g, b]) = s.color {
            p.push_str(&format!("<w:color w:val=\"{r:02X}{g:02X}{b:02X}\"/>"));
        }
        if let Some(z) = s.size {
            let z = (z * 2.0).round() as i32;
            p.push_str(&format!("<w:sz w:val=\"{z}\"/><w:szCs w:val=\"{z}\"/>"));
        }
        if s.underline {
            p.push_str("<w:u w:val=\"single\"/>");
        }
        if let Some([r, g, b]) = s.highlight {
            p.push_str(&format!("<w:shd w:val=\"clear\" w:color=\"auto\" w:fill=\"{r:02X}{g:02X}{b:02X}\"/>"));
        }
        if s.sup || s.sub {
            p.push_str(&format!("<w:vertAlign w:val=\"{}\"/>", if s.sup { "superscript" } else { "subscript" }));
        }
        if rtl {
            p.push_str("<w:rtl/>");
        }
        if p.is_empty() { p } else { format!("<w:rPr>{p}</w:rPr>") }
    }

    fn inlines(&mut self, list: &[Inline]) -> String {
        let mut out = String::new();
        for i in list {
            match i {
                Inline::Text { text, style, link } => {
                    let link = link.as_deref().filter(|l| safe_link(l));
                    let rtl = text.chars().any(is_rtl);
                    let r = format!(
                        "<w:r>{}<w:t xml:space=\"preserve\">{}</w:t></w:r>",
                        self.run_props(style, link.is_some(), rtl),
                        escape(text).replace('\u{2003}', "</w:t><w:tab/><w:t xml:space=\"preserve\">").replace('\n', "</w:t><w:br/><w:t xml:space=\"preserve\">")
                    );
                    match link {
                        Some(l) => {
                            let n = self.links.iter().position(|x| x == l).unwrap_or_else(|| {
                                self.links.push(l.to_string());
                                self.links.len() - 1
                            });
                            out.push_str(&format!("<w:hyperlink r:id=\"rLink{n}\">{r}</w:hyperlink>"));
                        }
                        None => out.push_str(&r),
                    }
                }
                Inline::Break => out.push_str("<w:r><w:br/></w:r>"),
                Inline::Image(r) => out.push_str(&self.image(r)),
                Inline::Note(n) => {
                    let body = self.inlines(n);
                    self.notes.push(body);
                    out.push_str(&format!("<w:r><w:rPr><w:vertAlign w:val=\"superscript\"/></w:rPr><w:footnoteReference w:id=\"{}\"/></w:r>", self.notes.len()));
                }
                Inline::PageNumber | Inline::PageCount => {
                    let f = if matches!(i, Inline::PageNumber) { "PAGE" } else { "NUMPAGES" };
                    out.push_str(&format!("<w:fldSimple w:instr=\" {f} \"><w:r><w:t>1</w:t></w:r></w:fldSimple>"));
                }
            }
        }
        out
    }

    fn image(&mut self, r: &ImageRef) -> String {
        let p = &self.doc.images[r.id];
        let (nw, nh) = p.points();
        let ratio = nh / nw;
        let mut w = r.width.or(r.height.map(|h| h / ratio)).unwrap_or(nw);
        let mut h = r.height.filter(|_| r.width.is_some()).unwrap_or(w * ratio);
        if w > self.width {
            h *= self.width / w;
            w = self.width;
        }
        self.drawings += 1;
        let (n, cx, cy) = (self.drawings, (w * 12700.0) as i64, (h * 12700.0) as i64);
        let alt = escape(&r.alt);
        format!("<w:r><w:drawing><wp:inline distT=\"0\" distB=\"0\" distL=\"0\" distR=\"0\"><wp:extent cx=\"{cx}\" cy=\"{cy}\"/><wp:docPr id=\"{n}\" name=\"Image {n}\" descr=\"{alt}\"/><a:graphic><a:graphicData uri=\"http://schemas.openxmlformats.org/drawingml/2006/picture\"><pic:pic><pic:nvPicPr><pic:cNvPr id=\"{n}\" name=\"Image {n}\"/><pic:cNvPicPr/></pic:nvPicPr><pic:blipFill><a:blip r:embed=\"rImg{}\"/><a:stretch><a:fillRect/></a:stretch></pic:blipFill><pic:spPr><a:xfrm><a:off x=\"0\" y=\"0\"/><a:ext cx=\"{cx}\" cy=\"{cy}\"/></a:xfrm><a:prstGeom prst=\"rect\"><a:avLst/></a:prstGeom></pic:spPr></pic:pic></a:graphicData></a:graphic></wp:inline></w:drawing></w:r>", r.id)
    }

    fn para(&mut self, style: &str, num: Option<(usize, usize)>, fmt: &ParaFmt, inlines: &[Inline], out: &mut String) {
        let mut p = String::new();
        if !style.is_empty() {
            p.push_str(&format!("<w:pStyle w:val=\"{style}\"/>"));
        }
        if let Some((level, id)) = num {
            p.push_str(&format!("<w:numPr><w:ilvl w:val=\"{level}\"/><w:numId w:val=\"{id}\"/></w:numPr>"));
        }
        let text = plain(inlines);
        if mostly_rtl(&text) || (self.rtl && !text.chars().any(char::is_alphabetic)) {
            p.push_str("<w:bidi/>");
        }
        let tw = |v: f32| (v * 20.0).round() as i32;
        if fmt.before.is_some() || fmt.after.is_some() || fmt.line.is_some() {
            p.push_str("<w:spacing");
            if let Some(v) = fmt.before {
                p.push_str(&format!(" w:before=\"{}\"", tw(v)));
            }
            if let Some(v) = fmt.after {
                p.push_str(&format!(" w:after=\"{}\"", tw(v)));
            }
            if let Some(v) = fmt.line {
                p.push_str(&format!(" w:line=\"{}\" w:lineRule=\"auto\"", (v * 240.0).round() as i32));
            }
            p.push_str("/>");
        }
        if fmt.indent.abs() > 0.5 || fmt.first.abs() > 0.5 {
            let kind = if fmt.first < 0.0 { "hanging" } else { "firstLine" };
            p.push_str(&format!("<w:ind w:left=\"{}\" w:{kind}=\"{}\"/>", tw(fmt.indent), tw(fmt.first.abs())));
        }
        let jc = match fmt.align {
            Align::Center => "center",
            Align::Right => "right",
            Align::Justify => "both",
            Align::Left | Align::Auto => "",
        };
        if !jc.is_empty() {
            p.push_str(&format!("<w:jc w:val=\"{jc}\"/>"));
        }
        let p = if p.is_empty() { p } else { format!("<w:pPr>{p}</w:pPr>") };
        let r = self.inlines(inlines);
        out.push_str(&format!("<w:p>{p}{r}</w:p>"));
    }

    fn blocks(&mut self, list: &[Block], out: &mut String, depth: usize) {
        for b in list {
            match b {
                Block::Heading { level, inlines, fmt } => {
                    self.para(&format!("Heading{}", (*level).clamp(1, 6)), None, fmt, inlines, out);
                }
                Block::Para { inlines, fmt } => self.para("", None, fmt, inlines, out),
                Block::Code { text, .. } => {
                    for l in text.trim_end_matches('\n').split('\n') {
                        self.para("SourceCode", None, &ParaFmt::default(), &[Inline::text(l.replace('\t', "    "))], out);
                    }
                    out.push_str("<w:p/>");
                }
                Block::Quote(b) => {
                    for b in b {
                        match b {
                            Block::Para { inlines, fmt } => self.para("Quote", None, &ParaFmt { indent: 0.0, ..*fmt }, inlines, out),
                            other => self.blocks(std::slice::from_ref(other), out, depth),
                        }
                    }
                }
                Block::List { start, items } => {
                    let id = match start {
                        Some(s) => {
                            self.ordered.push(*s);
                            self.ordered.len() + 1
                        }
                        None => 1,
                    };
                    let lvl = depth.min(8);
                    for item in items {
                        let mut first = true;
                        for b in item {
                            match b {
                                Block::Para { inlines, fmt } | Block::Heading { inlines, fmt, .. } => {
                                    let f = ParaFmt { after: fmt.after.or(Some(3.0)), ..*fmt };
                                    if first {
                                        self.para("", Some((lvl, id)), &f, inlines, out);
                                    } else {
                                        let f = ParaFmt { indent: 36.0 + 18.0 * lvl as f32, ..f };
                                        self.para("", None, &f, inlines, out);
                                    }
                                    first = false;
                                }
                                Block::List { .. } => {
                                    if first {
                                        self.para("", Some((lvl, id)), &ParaFmt::default(), &[], out);
                                        first = false;
                                    }
                                    self.blocks(std::slice::from_ref(b), out, depth + 1);
                                }
                                other => self.blocks(std::slice::from_ref(other), out, depth + 1),
                            }
                        }
                    }
                }
                Block::Table(t) => self.table(t, out),
                Block::Image(r) => {
                    let i = Inline::Image(r.clone());
                    self.para("", None, &ParaFmt::default(), &[i], out);
                }
                Block::Rule => out.push_str("<w:p><w:pPr><w:pBdr><w:bottom w:val=\"single\" w:sz=\"6\" w:space=\"1\" w:color=\"BBBBBB\"/></w:pBdr></w:pPr></w:p>"),
                Block::PageBreak => out.push_str("<w:p><w:r><w:br w:type=\"page\"/></w:r></w:p>"),
            }
        }
    }

    fn table(&mut self, t: &Table, out: &mut String) {
        let cols = t.columns().max(1);
        let total: f32 = t.widths.iter().sum();
        let widths: Vec<i32> = if t.widths.len() == cols && total > 0.0 {
            t.widths.iter().map(|w| (w / total * self.width * 20.0) as i32).collect()
        } else {
            vec![(self.width * 20.0 / cols as f32) as i32; cols]
        };
        out.push_str("<w:tbl><w:tblPr><w:tblW w:w=\"5000\" w:type=\"pct\"/>");
        if !t.borderless {
            out.push_str("<w:tblBorders>");
            for side in ["top", "left", "bottom", "right", "insideH", "insideV"] {
                out.push_str(&format!("<w:{side} w:val=\"single\" w:sz=\"4\" w:space=\"0\" w:color=\"BFBFBF\"/>"));
            }
            out.push_str("</w:tblBorders>");
        }
        out.push_str("<w:tblCellMar><w:top w:w=\"60\" w:type=\"dxa\"/><w:left w:w=\"100\" w:type=\"dxa\"/><w:bottom w:w=\"60\" w:type=\"dxa\"/><w:right w:w=\"100\" w:type=\"dxa\"/></w:tblCellMar></w:tblPr><w:tblGrid>");
        for w in &widths {
            out.push_str(&format!("<w:gridCol w:w=\"{w}\"/>"));
        }
        out.push_str("</w:tblGrid>");
        // Columns still covered by a cell of a row above: (rows left, span).
        let mut open: Vec<(u16, u16)> = vec![(0, 1); cols];
        for (y, row) in t.rows.iter().enumerate() {
            out.push_str("<w:tr>");
            if t.header && y == 0 {
                out.push_str("<w:trPr><w:tblHeader/></w:trPr>");
            }
            let mut cells = row.iter();
            let mut x = 0;
            while x < cols {
                if open[x].0 > 0 {
                    open[x].0 -= 1;
                    let span = open[x].1.max(1);
                    out.push_str(&format!("<w:tc><w:tcPr><w:gridSpan w:val=\"{span}\"/><w:vMerge/></w:tcPr><w:p/></w:tc>"));
                    x += span as usize;
                    continue;
                }
                let empty = Cell::new(Vec::new());
                let c = cells.next().unwrap_or(&empty);
                let span = c.colspan.max(1).min((cols - x) as u16);
                let w: i32 = widths[x..x + span as usize].iter().sum();
                let mut pr = format!("<w:tcW w:w=\"{w}\" w:type=\"dxa\"/>");
                if span > 1 {
                    pr.push_str(&format!("<w:gridSpan w:val=\"{span}\"/>"));
                }
                if c.rowspan > 1 {
                    pr.push_str("<w:vMerge w:val=\"restart\"/>");
                    open[x] = (c.rowspan - 1, span);
                }
                let head = t.header && y == 0;
                if let Some([r, g, b]) = c.fill.or(head.then_some([242, 242, 243])) {
                    pr.push_str(&format!("<w:shd w:val=\"clear\" w:color=\"auto\" w:fill=\"{r:02X}{g:02X}{b:02X}\"/>"));
                }
                out.push_str(&format!("<w:tc><w:tcPr>{pr}</w:tcPr>"));
                let full = std::mem::replace(&mut self.width, (w as f32 / 20.0 - 10.0).max(20.0));
                let mut body = String::new();
                for b in &c.blocks {
                    match b {
                        Block::Para { inlines, fmt } => {
                            let align = if fmt.align == Align::Auto { c.align } else { fmt.align };
                            let f = ParaFmt { align, after: fmt.after.or(Some(0.0)), ..*fmt };
                            let inl: Vec<Inline> = if head { inlines.iter().cloned().map(embolden).collect() } else { inlines.clone() };
                            self.para("", None, &f, &inl, &mut body);
                        }
                        other => self.blocks(std::slice::from_ref(other), &mut body, 0),
                    }
                }
                self.width = full;
                // A cell must end with a paragraph.
                if !body.ends_with("</w:p>") && !body.ends_with("<w:p/>") {
                    body.push_str("<w:p/>");
                }
                out.push_str(&body);
                out.push_str("</w:tc>");
                x += span as usize;
            }
            out.push_str("</w:tr>");
        }
        out.push_str("</w:tbl><w:p><w:pPr><w:spacing w:after=\"0\"/></w:pPr></w:p>");
    }
}

pub(super) fn embolden(i: Inline) -> Inline {
    match i {
        Inline::Text { text, mut style, link } => {
            style.bold = true;
            Inline::Text { text, style, link }
        }
        other => other,
    }
}
