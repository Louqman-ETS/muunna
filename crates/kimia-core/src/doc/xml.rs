//! Small helpers shared by the zip-of-XML formats (Word, OpenDocument, PowerPoint, EPUB).

use crate::{MAX_ENTRY, Result, invalid};
use roxmltree::Node;
use std::io::{Cursor, Read, Write};
use zip::{ZipArchive, ZipWriter, write::SimpleFileOptions};

pub struct Package {
    zip: ZipArchive<Cursor<Vec<u8>>>,
}

impl Package {
    pub fn open(data: Vec<u8>) -> Result<Package> {
        Ok(Package { zip: ZipArchive::new(Cursor::new(data)).map_err(invalid)? })
    }

    pub fn bytes(&mut self, name: &str) -> Option<Vec<u8>> {
        let name = name.trim_start_matches('/');
        let mut out = Vec::new();
        self.zip.by_name(name).ok()?.take(MAX_ENTRY).read_to_end(&mut out).ok()?;
        Some(out)
    }

    pub fn text(&mut self, name: &str) -> Option<String> {
        let bytes = self.bytes(name)?;
        Some(super::text::decode(&bytes))
    }
}

pub fn parse(xml: &str) -> Result<roxmltree::Document<'_>> {
    let opt = roxmltree::ParsingOptions { allow_dtd: true, nodes_limit: 50_000_000, ..Default::default() };
    roxmltree::Document::parse_with_options(xml, opt).map_err(invalid)
}

/// Attribute lookup by local name, whatever its namespace prefix.
pub fn attr<'a>(n: Node<'a, '_>, name: &str) -> Option<&'a str> {
    n.attributes().find(|a| a.name() == name).map(|a| a.value())
}

pub fn child<'a, 'i>(n: Node<'a, 'i>, name: &str) -> Option<Node<'a, 'i>> {
    n.children().find(|c| c.is_element() && c.tag_name().name() == name)
}

pub fn elements<'a, 'i>(n: Node<'a, 'i>) -> impl Iterator<Item = Node<'a, 'i>> {
    n.children().filter(|c| c.is_element())
}

pub fn escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 8);
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            // Characters XML 1.0 forbids would make Word reject the whole file.
            '\0'..='\x08' | '\x0b' | '\x0c' | '\x0e'..='\x1f' | '\u{fffe}' | '\u{ffff}' => {}
            c => out.push(c),
        }
    }
    out
}

/// Resolves `../media/x.png` against the folder of `base`.
pub fn resolve(base: &str, target: &str) -> String {
    if let Some(abs) = target.strip_prefix('/') {
        return abs.to_string();
    }
    let mut parts: Vec<&str> = base.split('/').collect();
    parts.pop();
    for p in target.split('/') {
        match p {
            ".." => {
                parts.pop();
            }
            "." | "" => {}
            p => parts.push(p),
        }
    }
    parts.join("/")
}

pub struct PackageWriter {
    zip: ZipWriter<Cursor<Vec<u8>>>,
}

impl PackageWriter {
    pub fn new() -> Self {
        PackageWriter { zip: ZipWriter::new(Cursor::new(Vec::new())) }
    }

    pub fn add(&mut self, name: &str, data: &[u8]) -> Result<()> {
        // Pictures are already compressed.
        let method = match name.rsplit('.').next() {
            Some("png" | "jpg" | "gif") => zip::CompressionMethod::Stored,
            _ if name == "mimetype" => zip::CompressionMethod::Stored,
            _ => zip::CompressionMethod::Deflated,
        };
        self.zip
            .start_file(name, SimpleFileOptions::default().compression_method(method))
            .map_err(invalid)?;
        self.zip.write_all(data)?;
        Ok(())
    }

    pub fn finish(self) -> Result<Vec<u8>> {
        Ok(self.zip.finish().map_err(invalid)?.into_inner())
    }
}
