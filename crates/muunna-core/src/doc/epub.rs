//! EPUB 2 and 3 reading, EPUB 3 writing.

use super::*;
use crate::{Error, Result, invalid};
use xml::{Package, PackageWriter, attr, escape};

pub fn read(data: Vec<u8>) -> Result<Document> {
    let mut pkg = Package::open(data)?;
    if let Some(enc) = pkg.text("META-INF/encryption.xml")
        && enc.contains("EncryptedData")
        && !enc.contains("http://www.idpf.org/2008/embedding")
        && !enc.contains("http://ns.adobe.com/pdf/enc#RC")
    {
        return Err(Error::Other("this book is protected by DRM".into()));
    }
    let container = pkg.text("META-INF/container.xml").ok_or_else(|| invalid("not an EPUB"))?;
    let opf_path = xml::parse(&container)?
        .descendants()
        .find(|n| n.tag_name().name() == "rootfile")
        .and_then(|n| attr(n, "full-path").map(str::to_string))
        .ok_or_else(|| invalid("no package in the EPUB"))?;
    let opf_text = pkg.text(&opf_path).ok_or_else(|| invalid("no package in the EPUB"))?;
    let opf = xml::parse(&opf_text)?;
    let meta = |name: &str| {
        opf.descendants().find(|n| n.tag_name().name() == name).and_then(|n| n.text()).map(|s| s.trim().to_string())
    };
    let mut doc = Document::default();
    doc.meta.title = meta("title");
    doc.meta.author = meta("creator");
    doc.meta.lang = meta("language");

    let items: std::collections::HashMap<&str, &str> = opf
        .descendants()
        .filter(|n| n.tag_name().name() == "item")
        .filter_map(|n| Some((attr(n, "id")?, attr(n, "href")?)))
        .collect();
    for r in opf.descendants().filter(|n| n.tag_name().name() == "itemref") {
        let Some(href) = attr(r, "idref").and_then(|id| items.get(id)) else { continue };
        let path = xml::resolve(&opf_path, &markdown::percent_decode(href));
        let Some(html) = pkg.text(&path) else { continue };
        let offset = doc.images.len();
        let part = html_read::read_with(&html, &mut |src| {
            if src.starts_with("data:") {
                return markdown::load_local(src, None);
            }
            pkg.bytes(&xml::resolve(&path, &markdown::percent_decode(src)))
        });
        let mut blocks = part.blocks;
        if blocks.is_empty() {
            continue;
        }
        super::shift_images(&mut blocks, offset);
        doc.images.extend(part.images);
        if !doc.blocks.is_empty() {
            doc.blocks.push(Block::PageBreak);
        }
        doc.blocks.append(&mut blocks);
    }
    if doc.blocks.is_empty() {
        return Err(invalid("the book has no readable chapter"));
    }
    Ok(doc)
}

pub fn write(doc: &Document) -> Result<Vec<u8>> {
    let title = doc.title().unwrap_or_else(|| "Document".into());
    let lang = doc.lang();
    let rtl = doc.rtl();
    let src = |id: usize| format!("images/{}.{}", id + 1, doc.images[id].ext);

    // One file per top level heading keeps readers fast and gives real chapters.
    let top = doc
        .blocks
        .iter()
        .filter_map(|b| if let Block::Heading { level, .. } = b { Some(*level) } else { None })
        .min();
    let mut chapters: Vec<(Option<String>, Vec<Block>)> = vec![(None, Vec::new())];
    for b in &doc.blocks {
        if let Block::Heading { level, inlines, .. } = b
            && Some(*level) == top
        {
            chapters.push((Some(plain(inlines).replace('\n', " ")), Vec::new()));
        }
        if !matches!(b, Block::PageBreak) {
            chapters.last_mut().unwrap().1.push(b.clone());
        }
    }
    chapters.retain(|c| !c.1.is_empty());
    if chapters.is_empty() {
        chapters.push((None, Vec::new()));
    }

    let dir = if rtl { " dir=\"rtl\"" } else { "" };
    let head = |t: &str| {
        format!(
            "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<!DOCTYPE html>\n<html xmlns=\"http://www.w3.org/1999/xhtml\" xmlns:epub=\"http://www.idpf.org/2007/ops\" xml:lang=\"{lang}\" lang=\"{lang}\"{dir}>\n<head>\n<title>{}</title>\n<link rel=\"stylesheet\" type=\"text/css\" href=\"style.css\"/>\n</head>\n<body>\n",
            escape(t)
        )
    };
    let mut pkg = PackageWriter::new();
    pkg.add("mimetype", b"application/epub+zip")?;
    pkg.add("META-INF/container.xml", b"<?xml version=\"1.0\"?>\n<container version=\"1.0\" xmlns=\"urn:oasis:names:tc:opendocument:xmlns:container\"><rootfiles><rootfile full-path=\"OEBPS/content.opf\" media-type=\"application/oebps-package+xml\"/></rootfiles></container>")?;
    pkg.add("OEBPS/style.css", b"body{line-height:1.5}h1,h2,h3{line-height:1.25}img{max-width:100%}pre{white-space:pre-wrap;font-size:.85em}blockquote{margin:1em 0 1em 1em;padding-left:1em;border-left:2px solid #999}table{border-collapse:collapse}td,th{border:1px solid #999;padding:.3em .5em;vertical-align:top}")?;

    let (mut manifest, mut spine, mut nav) = (String::new(), String::new(), String::new());
    for (i, (name, blocks)) in chapters.iter().enumerate() {
        let n = i + 1;
        let label = name.clone().filter(|s| !s.trim().is_empty()).unwrap_or_else(|| title.clone());
        let mut body = head(&label);
        let mut w = html_write::Html { src: &src, notes: Vec::new(), rtl };
        w.blocks(blocks, &mut body);
        w.end_notes(&mut body);
        body.push_str("</body>\n</html>\n");
        pkg.add(&format!("OEBPS/chapter-{n}.xhtml"), body.as_bytes())?;
        manifest.push_str(&format!("<item id=\"c{n}\" href=\"chapter-{n}.xhtml\" media-type=\"application/xhtml+xml\"/>\n"));
        spine.push_str(&format!("<itemref idref=\"c{n}\"/>\n"));
        nav.push_str(&format!("<li><a href=\"chapter-{n}.xhtml\">{}</a></li>\n", escape(&label)));
    }
    for (i, p) in doc.images.iter().enumerate() {
        pkg.add(&format!("OEBPS/{}", src(i)), &p.data)?;
        manifest.push_str(&format!("<item id=\"i{i}\" href=\"{}\" media-type=\"{}\"/>\n", src(i), p.mime()));
    }
    let nav_doc = format!("{}<nav epub:type=\"toc\"><h1>{}</h1><ol>\n{nav}</ol></nav>\n</body>\n</html>\n", head(&title), escape(&title));
    pkg.add("OEBPS/nav.xhtml", nav_doc.as_bytes())?;

    let author = doc.meta.author.as_ref().map(|a| format!("<dc:creator>{}</dc:creator>\n", escape(a))).unwrap_or_default();
    let ppd = if rtl { " page-progression-direction=\"rtl\"" } else { "" };
    // The identifier only has to be stable for the same content.
    let id = {
        use std::hash::{DefaultHasher, Hash, Hasher};
        let mut h = DefaultHasher::new();
        title.hash(&mut h);
        doc.blocks.len().hash(&mut h);
        plain_blocks(&doc.blocks[..doc.blocks.len().min(20)]).hash(&mut h);
        h.finish()
    };
    pkg.add("OEBPS/content.opf", format!(
        "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<package xmlns=\"http://www.idpf.org/2007/opf\" version=\"3.0\" unique-identifier=\"uid\" xml:lang=\"{lang}\">\n<metadata xmlns:dc=\"http://purl.org/dc/elements/1.1/\">\n<dc:identifier id=\"uid\">urn:muunna:{id:016x}</dc:identifier>\n<dc:title>{}</dc:title>\n<dc:language>{lang}</dc:language>\n{author}<meta property=\"dcterms:modified\">{}</meta>\n</metadata>\n<manifest>\n<item id=\"nav\" href=\"nav.xhtml\" media-type=\"application/xhtml+xml\" properties=\"nav\"/>\n<item id=\"css\" href=\"style.css\" media-type=\"text/css\"/>\n{manifest}</manifest>\n<spine{ppd}>\n{spine}</spine>\n</package>\n",
        escape(&title), now_iso()
    ).as_bytes())?;
    pkg.finish()
}

/// Current time as `YYYY-MM-DDThh:mm:ssZ`.
pub fn now_iso() -> String {
    let secs = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
    let days = (secs / 86400) as i64;
    // Civil date from a day count (Howard Hinnant's algorithm).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    let t = secs % 86400;
    format!("{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}Z", t / 3600, t / 60 % 60, t % 60)
}
