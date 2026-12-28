//! Choosing fonts, their measures, and turning words into glyphs.

use crate::doc::pdf_write;
use std::collections::HashMap;
use std::rc::Rc;
use typst::layout::Abs;
use typst::text::{FontInstance, FontStretch, FontStyle, FontVariant, FontVariations, FontWeight};

/// Lengths are in ems.
#[derive(Clone, Copy)]
pub struct Glyph {
    pub id: u16,
    pub adv: f32,
    pub dx: f32,
    pub dy: f32,
    /// The characters it stands for.
    pub from: u32,
    pub to: u32,
}

pub struct Shaped {
    pub text: String,
    pub glyphs: Vec<Glyph>,
    pub w: f32,
    pub count: usize,
}

pub struct Face {
    pub font: FontInstance,
    pub up: f32,
    pub down: f32,
    pub under: (f32, f32),
    pub strike: (f32, f32),
    /// The font has no such style: it is imitated.
    pub embolden: bool,
    pub slant: bool,
    simple: HashMap<char, Option<(u16, f32)>>,
}

type Words = HashMap<String, Rc<Shaped>>;

#[derive(Default)]
pub struct Fonts {
    pub faces: Vec<Face>,
    found: HashMap<(Rc<str>, bool, bool), usize>,
    fallback: HashMap<(char, bool, bool), Option<usize>>,
    by_id: HashMap<(usize, bool, bool), usize>,
    words: HashMap<(usize, bool, bool), Words>,
}

/// What Word would use for a font that is missing, best first: same widths, then same look.
fn substitutes(name: &str) -> &'static [&'static str] {
    match name {
        "calibri" | "calibri light" => &["carlito", "calibri", "aptos", "liberation sans", "arial", "helvetica"],
        "cambria" | "cambria math" => &["cambria", "caladea", "times new roman", "liberation serif", "times"],
        "aptos" | "aptos display" | "aptos light" | "segoe ui" => &["aptos", "carlito", "calibri", "segoe ui", "liberation sans", "arial", "helvetica"],
        "arial" | "helvetica" | "helvetica neue" | "arial mt" | "arialmt" => &["arial", "liberation sans", "helvetica", "arimo", "nimbus sans"],
        "times new roman" | "times" | "timesnewromanpsmt" => &["times new roman", "liberation serif", "times", "tinos", "nimbus roman"],
        "courier new" | "courier" | "consolas" | "lucida console" | "menlo" | "monaco" => {
            &["courier new", "liberation mono", "courier", "menlo", "cousine", "dejavu sans mono"]
        }
        "arial narrow" => &["liberation sans narrow", "arial"],
        "georgia" => &["gelasio", "times new roman", "liberation serif"],
        "verdana" | "tahoma" => &["dejavu sans", "arial", "liberation sans"],
        "garamond" => &["eb garamond", "times new roman", "liberation serif"],
        "comic sans ms" => &["comic neue", "comic relief", "arial", "liberation sans"],
        _ => &[],
    }
}

const SANS: &[&str] = &["arial", "liberation sans", "helvetica", "carlito", "dejavu sans"];
const SERIF: &[&str] = &["times new roman", "liberation serif", "times", "caladea", "libertinus serif"];

impl Fonts {
    fn add(&mut self, id: usize, bold: bool, italic: bool) -> Option<usize> {
        if let Some(f) = self.by_id.get(&(id, bold, italic)) {
            return Some(*f);
        }
        let store = pdf_write::fonts();
        let font = store.font(id)?;
        let info = store.book().info(id)?;
        let light = info.variant.weight.to_number() < 550;
        let straight = info.variant.style == FontStyle::Normal;
        let variable = font.info().axes.iter().any(|a| format!("{:?}", a.tag).contains("wght"));
        let font = font.instantiate(variant(bold, italic), Abs::pt(11.0), &FontVariations::default());
        let (up, down, under, strike) = measures(&font);
        self.faces.push(Face { up, down, under, strike, embolden: bold && light && !variable, slant: italic && straight, simple: HashMap::new(), font });
        self.by_id.insert((id, bold, italic), self.faces.len() - 1);
        Some(self.faces.len() - 1)
    }

    pub fn face(&mut self, name: &Rc<str>, bold: bool, italic: bool) -> usize {
        let key = (name.clone(), bold, italic);
        if let Some(f) = self.found.get(&key) {
            return *f;
        }
        let book = pdf_write::fonts().book();
        let low = name.trim().trim_start_matches('@').to_lowercase();
        let v = variant(bold, italic);
        let serif = ["roman", "serif", "garamond", "bookman", "palatino", "century", "baskerville", "minion", "didot", "caslon"].iter().any(|k| low.contains(k))
            && !low.contains("sans")
            && !low.contains("century gothic");
        let mut names = vec![low.as_str()];
        // "Arial Bold" and such: the style is part of the name.
        let short = [" bold", " light", " medium", " semibold", " black", " regular", " italic"].iter().fold(low.as_str(), |s, k| s.strip_suffix(k).unwrap_or(s));
        names.push(short);
        names.extend(substitutes(&low));
        names.extend(substitutes(short));
        names.extend(if serif { SERIF.iter().chain(SANS) } else { SANS.iter().chain(SERIF) });
        let id = names.iter().find_map(|n| book.select(n, v)).or_else(|| book.select_fallback(None, v, "a")).unwrap_or(0);
        let f = self.add(id, bold, italic).unwrap_or(0);
        self.found.insert(key, f);
        f
    }

    /// The face that draws a character: the wanted one, or another that holds it.
    fn holds(&mut self, face: usize, c: char) -> bool {
        self.simple(face, c).is_some() || c.is_control() || matches!(c, '\u{200b}'..='\u{200f}' | '\u{ad}' | '\u{fe00}'..='\u{fe0f}' | '\u{2060}')
    }

    pub fn for_char(&mut self, face: usize, c: char, bold: bool, italic: bool) -> usize {
        if self.holds(face, c) {
            return face;
        }
        if let Some(f) = self.fallback.get(&(c, bold, italic)) {
            return f.unwrap_or(face);
        }
        let book = pdf_write::fonts().book();
        let like = self.faces[face].font.font().info();
        let id = book.select_fallback(Some(like), variant(bold, italic), &c.to_string());
        let f = id.and_then(|id| self.add(id, bold, italic));
        self.fallback.insert((c, bold, italic), f);
        f.unwrap_or(face)
    }

    pub fn simple(&mut self, face: usize, c: char) -> Option<(u16, f32)> {
        let f = &mut self.faces[face];
        if let Some(g) = f.simple.get(&c) {
            return *g;
        }
        let ttf = f.font.ttf();
        let upem = ttf.units_per_em() as f32;
        let find = |c| ttf.glyph_index(c).filter(|g| g.0 != 0);
        let g = find(c)
            .or_else(|| match c {
                '\u{a0}' | '\u{202f}' | '\u{2002}'..='\u{200a}' | '\u{3000}' => find(' '),
                '\u{2011}' | '\u{2010}' => find('-'),
                _ => None,
            })
            .map(|g| {
                let mut w = ttf.glyph_hor_advance(g).unwrap_or(0) as f32 / upem;
                if find(c).is_none() {
                    w = match c {
                        '\u{202f}' | '\u{2009}' => 0.2,
                        '\u{2002}' => 0.5,
                        '\u{2003}' | '\u{3000}' => 1.0,
                        _ => w,
                    };
                }
                (g.0, w)
            });
        f.simple.insert(c, g);
        g
    }

    pub fn shape(&mut self, face: usize, text: &str, kern: bool, rtl: bool) -> Rc<Shaped> {
        if let Some(s) = self.words.get(&(face, kern, rtl)).and_then(|w| w.get(text)) {
            return s.clone();
        }
        let plain = !kern
            && !rtl
            && text.chars().all(|c| {
                matches!(c, ' '..='~' | '\u{a0}'..='\u{ac}' | '\u{ae}'..='\u{2ff}' | '\u{370}'..='\u{482}' | '\u{48a}'..='\u{58f}'
                    | '\u{1e00}'..='\u{200a}' | '\u{2010}'..='\u{2027}' | '\u{202f}'..='\u{205f}' | '\u{2070}'..='\u{20cf}' | '\u{2100}'..='\u{2bff}' | '\u{3000}'..='\u{9fff}' | '\u{ff00}'..='\u{ffef}')
            });
        let mut glyphs = Vec::with_capacity(text.len());
        if plain {
            for (i, c) in text.char_indices() {
                let (id, adv) = self.simple(face, c).unwrap_or((0, 0.5));
                glyphs.push(Glyph { id, adv, dx: 0.0, dy: 0.0, from: i as u32, to: (i + c.len_utf8()) as u32 });
            }
        } else {
            let f = &self.faces[face].font;
            let mut b = rustybuzz::UnicodeBuffer::new();
            b.push_str(text);
            b.guess_segment_properties();
            b.set_direction(if rtl { rustybuzz::Direction::RightToLeft } else { rustybuzz::Direction::LeftToRight });
            let feature = |tag: &[u8; 4], on| rustybuzz::Feature::new(rustybuzz::ttf_parser::Tag::from_bytes(tag), u32::from(on), ..);
            let latin = text.chars().all(|c| (c as u32) < 0x590);
            let features = [feature(b"kern", kern || !latin), feature(b"liga", !latin), feature(b"clig", !latin), feature(b"calt", !latin)];
            let out = rustybuzz::shape(f.rusty(), &features, b);
            let k = 1.0 / f.ttf().units_per_em() as f32;
            let info = out.glyph_infos();
            let mut starts: Vec<u32> = info.iter().map(|g| g.cluster).collect();
            starts.sort_unstable();
            starts.dedup();
            for (g, p) in info.iter().zip(out.glyph_positions()) {
                let next = starts.partition_point(|s| *s <= g.cluster);
                let to = starts.get(next).copied().unwrap_or(text.len() as u32);
                glyphs.push(Glyph { id: g.glyph_id as u16, adv: p.x_advance as f32 * k, dx: p.x_offset as f32 * k, dy: p.y_offset as f32 * k, from: g.cluster, to });
            }
        }
        let s = Rc::new(Shaped { w: glyphs.iter().map(|g| g.adv).sum(), count: text.chars().count(), text: text.to_string(), glyphs });
        self.words.entry((face, kern, rtl)).or_default().insert(text.to_string(), s.clone());
        s
    }
}

pub fn variant(bold: bool, italic: bool) -> FontVariant {
    FontVariant::new(
        if italic { FontStyle::Italic } else { FontStyle::Normal },
        if bold { FontWeight::BOLD } else { FontWeight::REGULAR },
        FontStretch::NORMAL,
    )
}

/// Height above and under the base line as Word counts them, and the lines drawn on text.
fn measures(font: &FontInstance) -> (f32, f32, (f32, f32), (f32, f32)) {
    let f = font.ttf();
    let k = 1.0 / f.units_per_em() as f32;
    let hhea = f.tables().hhea;
    let (ha, hd, gap) = (hhea.ascender as f32, -hhea.descender as f32, hhea.line_gap as f32);
    let (mut up, mut down) = (ha, hd);
    let mut lead = gap.max(0.0);
    if let Some(o) = f.tables().os2 {
        if o.use_typographic_metrics() {
            (up, down, lead) = (o.typographic_ascender() as f32, -o.typographic_descender() as f32, o.typographic_line_gap().max(0) as f32);
        } else {
            let (wa, wd) = (o.windows_ascender() as f32, -o.windows_descender() as f32);
            if wa + wd > 0.0 {
                (up, down) = (wa, wd);
                lead = (gap - ((wa + wd) - (ha + hd))).max(0.0);
            }
        }
    }
    let u = f.underline_metrics().map_or((-0.1, 0.05), |u| (u.position as f32 * k, (u.thickness as f32 * k).max(0.02)));
    let s = f.strikeout_metrics().map_or((0.26, 0.05), |u| (u.position as f32 * k, (u.thickness as f32 * k).max(0.02)));
    ((up + lead) * k, down * k, u, s)
}
