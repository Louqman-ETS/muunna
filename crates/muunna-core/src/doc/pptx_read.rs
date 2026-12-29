//! PowerPoint (.pptx) reader: the text, tables, pictures and notes of each slide, in reading order.
//! Positions, backgrounds and animations are not kept.

use super::*;
use crate::{Result, invalid};
use roxmltree::Node;
use std::collections::HashMap;
use xml::{Package, attr, child, elements};

pub fn read(data: Vec<u8>) -> Result<Document> {
    let mut pkg = Package::open(data)?;
    let main = pkg.text("ppt/presentation.xml").ok_or_else(|| invalid("not a PowerPoint file"))?;
    let rels = rels(&mut pkg, "ppt/_rels/presentation.xml.rels", "ppt/presentation.xml");
    let tree = xml::parse(&main)?;
    let slides: Vec<String> = tree
        .descendants()
        .filter(|n| n.tag_name().name() == "sldId")
        .filter_map(|n| n.attributes().find(|a| a.name() == "id" && a.namespace().is_some()).map(|a| a.value()))
        .filter_map(|id| rels.get(id).cloned())
        .collect();
    let mut doc = Document::default();
    // Slides are landscape, and so is the page.
    doc.meta.page = Some(Page { width: 841.9, height: 595.3, top: 50.0, right: 56.0, bottom: 50.0, left: 56.0 });
    for (i, path) in slides.iter().enumerate() {
        let Some(s) = pkg.text(path) else { continue };
        let Ok(t) = xml::parse(&s) else { continue };
        if attr(t.root_element(), "show") == Some("0") {
            continue;
        }
        let r = match path.rsplit_once('/') {
            Some((d, f)) => self::rels(&mut pkg, &format!("{d}/_rels/{f}.rels"), path),
            None => HashMap::new(),
        };
        if i > 0 && !doc.blocks.is_empty() {
            doc.blocks.push(Block::PageBreak);
        }
        let Some(shapes) = t.descendants().find(|n| n.tag_name().name() == "spTree") else { continue };
        let mut found: Vec<(i64, i64, Vec<Block>)> = Vec::new();
        shape_tree(shapes, &r, &mut pkg, &mut doc, &mut found);
        // Titles first, then top to bottom, left to right.
        found.sort_by_key(|f| (f.0, f.1));
        doc.blocks.extend(found.into_iter().flat_map(|f| f.2));
    }
    if doc.blocks.iter().all(|b| matches!(b, Block::PageBreak)) {
        return Err(invalid("no text or picture on the slides"));
    }
    Ok(doc)
}

fn rels(pkg: &mut Package, path: &str, base: &str) -> HashMap<String, String> {
    let mut out = HashMap::new();
    if let Some(s) = pkg.text(path)
        && let Ok(t) = xml::parse(&s)
    {
        for n in elements(t.root_element()) {
            if let (Some(id), Some(target)) = (attr(n, "Id"), attr(n, "Target")) {
                let ext = attr(n, "TargetMode") == Some("External");
                out.insert(id.into(), if ext { target.into() } else { xml::resolve(base, target) });
            }
        }
    }
    out
}

fn shape_tree(tree: Node, rels: &HashMap<String, String>, pkg: &mut Package, doc: &mut Document, out: &mut Vec<(i64, i64, Vec<Block>)>) {
    for n in elements(tree) {
        let off = n.descendants().find(|n| n.tag_name().name() == "off");
        let pos = |a: &str| off.and_then(|o| attr(o, a)?.parse::<i64>().ok());
        // Shapes placed by the layout have no position of their own.
        let key = (pos("y").unwrap_or(3_000_000), pos("x").unwrap_or(0));
        match n.tag_name().name() {
            "grpSp" => shape_tree(n, rels, pkg, doc, out),
            "sp" => {
                let ph = n.descendants().find(|n| n.tag_name().name() == "ph").map(|p| attr(p, "type").unwrap_or("body"));
                if matches!(ph, Some("sldNum" | "dt" | "ftr")) {
                    continue;
                }
                let Some(body) = child(n, "txBody") else { continue };
                doc.lost.skip(body);
                if matches!(ph, Some("title" | "ctrTitle")) {
                    let mut inlines = Vec::new();
                    for p in elements(body).filter(|p| p.tag_name().name() == "p") {
                        if !inlines.is_empty() {
                            inlines.push(Inline::Break);
                        }
                        runs(p, rels, &mut inlines);
                    }
                    if !plain(&inlines).trim().is_empty() {
                        out.push((-1, 0, vec![Block::Heading { level: 1, inlines, fmt: ParaFmt::default() }]));
                    }
                } else {
                    let b = text_body(body, rels, ph == Some("body"));
                    if !b.is_empty() {
                        out.push((key.0, key.1, b));
                    }
                }
            }
            "pic" => {
                let id = n.descendants().find(|n| n.tag_name().name() == "blip").and_then(|b| attr(b, "embed"));
                let ext = n.descendants().find(|n| n.tag_name().name() == "ext" && attr(*n, "cx").is_some());
                let emu = |a: &str| ext.and_then(|e| attr(e, a)?.parse::<f32>().ok()).map(|v| v / 12700.0);
                if let Some(id) = id.and_then(|i| rels.get(i)).and_then(|p| pkg.bytes(p)).and_then(|d| doc.add_image(d)) {
                    let alt = n
                        .descendants()
                        .find(|n| n.tag_name().name() == "cNvPr")
                        .and_then(|c| attr(c, "descr"))
                        .unwrap_or("")
                        .to_string();
                    out.push((key.0, key.1, vec![Block::Image(ImageRef { id, width: emu("cx"), height: emu("cy"), alt })]));
                }
            }
            "graphicFrame" => {
                doc.lost.skip(n);
                for t in n.descendants().filter(|n| n.tag_name().name() == "tbl") {
                    let mut table = Table { header: true, ..Default::default() };
                    for tr in elements(t).filter(|n| n.tag_name().name() == "tr") {
                        let mut row = Vec::new();
                        for tc in elements(tr).filter(|n| n.tag_name().name() == "tc") {
                            if attr(tc, "hMerge").is_some() || attr(tc, "vMerge").is_some() {
                                continue;
                            }
                            let num = |a: &str| attr(tc, a).and_then(|v| v.parse().ok()).unwrap_or(1u16).clamp(1, 200);
                            let blocks = child(tc, "txBody").map(|b| text_body(b, rels, false)).unwrap_or_default();
                            row.push(Cell { colspan: num("gridSpan"), rowspan: num("rowSpan"), ..Cell::new(blocks) });
                        }
                        table.rows.push(row);
                    }
                    if !table.rows.is_empty() {
                        out.push((key.0, key.1, vec![Block::Table(table)]));
                    }
                }
            }
            "AlternateContent" => doc.lost.skip(n),
            _ => {}
        }
    }
}

fn text_body(body: Node, rels: &HashMap<String, String>, bullets: bool) -> Vec<Block> {
    let mut out: Vec<Block> = Vec::new();
    for p in elements(body).filter(|p| p.tag_name().name() == "p") {
        let mut inlines = Vec::new();
        runs(p, rels, &mut inlines);
        if plain(&inlines).trim().is_empty() {
            continue;
        }
        let pr = child(p, "pPr");
        let level = pr.and_then(|p| attr(p, "lvl")?.parse::<usize>().ok()).unwrap_or(0).min(6);
        let has = |t: &str| pr.is_some_and(|p| child(p, t).is_some());
        let number = has("buAutoNum");
        let listed = !has("buNone") && (bullets || number || has("buChar"));
        if !listed {
            out.push(Block::para(inlines));
            continue;
        }
        let start = number.then_some(1);
        // Descend into the last item until the wanted level is reached.
        let mut target = &mut out;
        for _ in 0..level {
            if !matches!(target.last(), Some(Block::List { items, .. }) if !items.is_empty()) {
                break;
            }
            let Some(Block::List { items, .. }) = target.last_mut() else { unreachable!() };
            target = items.last_mut().unwrap();
        }
        match target.last_mut() {
            Some(Block::List { items, start: s }) if s.is_some() == number => items.push(vec![Block::para(inlines)]),
            _ => target.push(Block::List { start, items: vec![vec![Block::para(inlines)]] }),
        }
    }
    out
}

fn runs(p: Node, rels: &HashMap<String, String>, out: &mut Vec<Inline>) {
    for r in elements(p) {
        match r.tag_name().name() {
            "r" | "fld" => {
                let pr = child(r, "rPr");
                let on = |a: &str| pr.and_then(|p| attr(p, a)).is_some_and(|v| v == "1" || v == "true");
                let style = Style {
                    bold: on("b"),
                    italic: on("i"),
                    underline: pr.and_then(|p| attr(p, "u")).is_some_and(|u| u != "none"),
                    ..Default::default()
                };
                let link = pr
                    .and_then(|p| child(p, "hlinkClick"))
                    .and_then(|h| attr(h, "id"))
                    .and_then(|id| rels.get(id))
                    .filter(|l| l.contains("://") || l.starts_with("mailto:"))
                    .map(|l| Arc::from(l.as_str()));
                push_text(out, child(r, "t").and_then(|t| t.text()).unwrap_or(""), &style, &link);
            }
            "br" => out.push(Inline::Break),
            _ => {}
        }
    }
}
