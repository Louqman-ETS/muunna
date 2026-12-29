//! Colours, fonts and fills of a presentation.

use super::tint::Tint;
use crate::doc::parse_color;
use crate::doc::xml::{attr, child, elements};
use crate::word::model::{Border, BorderKind, Paint, Rgb};
use roxmltree::Node;
use std::collections::HashMap;
use std::rc::Rc;

/// Colour and opacity.
pub type Ink = (Rgb, f32);

/// A finite number: anything else in a file is a mistake.
pub fn number(v: Option<&str>) -> Option<f32> {
    v?.trim().parse::<f32>().ok().filter(|v| v.is_finite())
}

/// From the units of the file to points.
pub fn emu(v: Option<&str>) -> Option<f32> {
    number(v).map(|v| (v / 12700.0).clamp(-100_000.0, 100_000.0))
}

/// A share written in thousandths of a percent, or with a percent sign.
pub fn share(v: Option<&str>) -> Option<f32> {
    let v = v?;
    match v.strip_suffix('%') {
        Some(p) => number(Some(p)).map(|p| p / 100.0),
        None => number(Some(v)).map(|v| v / 100_000.0),
    }
}

pub fn on(v: Option<&str>) -> bool {
    matches!(v, Some("1" | "true" | "on"))
}

/// Latin, east Asian and complex fonts.
type Family = [Option<Rc<str>>; 3];

#[derive(Default)]
pub struct Theme<'a> {
    colors: HashMap<String, Rgb>,
    major: Family,
    minor: Family,
    fills: Vec<Node<'a, 'a>>,
    backs: Vec<Node<'a, 'a>>,
    lines: Vec<Node<'a, 'a>>,
    /// The file that names the pictures of the theme.
    pub part: String,
}

impl<'a> Theme<'a> {
    pub fn new(root: Node<'a, 'a>, part: &str) -> Self {
        let find = |name: &str| root.descendants().find(|n| n.tag_name().name() == name);
        let family = |name: &str| {
            let f = find(name);
            ["latin", "ea", "cs"].map(|k| f.and_then(|f| child(f, k)).and_then(|n| attr(n, "typeface")).filter(|t| !t.is_empty()).map(Rc::from))
        };
        let list = |name: &str| find(name).map(|n| elements(n).collect()).unwrap_or_default();
        let mut colors = HashMap::new();
        for c in find("clrScheme").iter().flat_map(|c| elements(*c)) {
            if let Some((rgb, _)) = elements(c).next().and_then(|v| Palette::default().ink(v)) {
                colors.insert(c.tag_name().name().to_string(), rgb);
            }
        }
        Theme { colors, major: family("majorFont"), minor: family("minorFont"), fills: list("fillStyleLst"), backs: list("bgFillStyleLst"), lines: list("lnStyleLst"), part: part.to_string() }
    }

    /// The font behind a name such as "+mn-lt".
    pub fn font(&self, name: &str) -> Option<Rc<str>> {
        let family = match name.get(..4) {
            Some("+mj-") => &self.major,
            Some("+mn-") => &self.minor,
            _ => return Some(name).filter(|n| !n.is_empty()).map(Rc::from),
        };
        family[match &name[4..] {
            "ea" => 1,
            "cs" => 2,
            _ => 0,
        }]
        .clone()
    }
}

/// How the names of colours are read on one slide.
#[derive(Default, Clone)]
pub struct Palette<'t> {
    pub theme: Option<&'t Theme<'t>>,
    /// Text and background to dark and light.
    pub map: HashMap<String, String>,
    /// The colour that a style of the theme is given.
    pub given: Option<Ink>,
}

/// What a shape is filled with.
#[derive(Clone)]
pub enum Filling {
    Nothing,
    Paint(Paint),
    Picture(Fill),
}

/// Where a picture is named.
#[derive(Clone)]
pub enum Source {
    /// A relation of the part that states the filling.
    Here(String),
    /// A relation of the theme.
    Theme(String),
    /// The name of the picture in the file.
    Part(String),
}

/// A picture that fills a shape.
#[derive(Clone)]
pub struct Fill {
    pub from: Source,
    pub crop: [f32; 4],
    pub opacity: f32,
    /// Repeated: scale and first place.
    pub tile: Option<[f32; 4]>,
    pub tints: Vec<Tint>,
}

fn linear(c: f32) -> f32 {
    if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
}

fn gamma(c: f32) -> f32 {
    if c <= 0.003_130_8 { c * 12.92 } else { 1.055 * c.powf(1.0 / 2.4) - 0.055 }
}

/// Hue in turns, saturation, lightness.
fn to_hsl(c: [f32; 3]) -> [f32; 3] {
    let (max, min) = (c[0].max(c[1]).max(c[2]), c[0].min(c[1]).min(c[2]));
    let (l, d) = ((max + min) / 2.0, max - min);
    if d <= 0.0 {
        return [0.0, 0.0, l];
    }
    let s = d / (1.0 - (2.0 * l - 1.0).abs()).max(1e-6);
    let h = if max == c[0] {
        ((c[1] - c[2]) / d).rem_euclid(6.0)
    } else if max == c[1] {
        (c[2] - c[0]) / d + 2.0
    } else {
        (c[0] - c[1]) / d + 4.0
    };
    [h / 6.0, s, l]
}

fn from_hsl([h, s, l]: [f32; 3]) -> [f32; 3] {
    let a = s * l.min(1.0 - l);
    [0.0, 8.0, 4.0].map(|n: f32| {
        let k = (n + h.rem_euclid(1.0) * 12.0).rem_euclid(12.0);
        l - a * (k - 3.0).min(9.0 - k).clamp(-1.0, 1.0)
    })
}

fn named(name: &str) -> Option<Rgb> {
    // "dkBlue", "ltGray" and "medPurple" are short for the names of the web.
    let long = [("dk", "dark"), ("lt", "light"), ("med", "medium")].iter().find_map(|(a, b)| name.strip_prefix(a).filter(|r| r.starts_with(|c: char| c.is_ascii_uppercase())).map(|r| format!("{b}{r}")));
    let name = long.unwrap_or_else(|| name.to_string()).to_ascii_lowercase();
    Some(match name.as_str() {
        "black" => [0; 3],
        "white" => [255; 3],
        "red" => [255, 0, 0],
        "lime" => [0, 255, 0],
        "blue" => [0, 0, 255],
        "yellow" => [255, 255, 0],
        "cyan" | "aqua" => [0, 255, 255],
        "magenta" | "fuchsia" => [255, 0, 255],
        "green" => [0, 128, 0],
        "navy" => [0, 0, 128],
        "maroon" => [128, 0, 0],
        "olive" => [128, 128, 0],
        "teal" => [0, 128, 128],
        "purple" => [128, 0, 128],
        "gray" | "grey" => [128; 3],
        "silver" => [192; 3],
        "orange" => [255, 165, 0],
        "gold" => [255, 215, 0],
        "pink" => [255, 192, 203],
        "brown" => [165, 42, 42],
        "tan" => [210, 180, 140],
        "beige" => [245, 245, 220],
        "ivory" => [255, 255, 240],
        "crimson" => [220, 20, 60],
        "coral" => [255, 127, 80],
        "tomato" => [255, 99, 71],
        "indigo" => [75, 0, 130],
        "violet" => [238, 130, 238],
        "turquoise" => [64, 224, 208],
        "skyblue" => [135, 206, 235],
        "steelblue" => [70, 130, 180],
        "royalblue" => [65, 105, 225],
        "cornflowerblue" => [100, 149, 237],
        "firebrick" => [178, 34, 34],
        "forestgreen" => [34, 139, 34],
        "seagreen" => [46, 139, 87],
        "slategray" | "slategrey" => [112, 128, 144],
        "whitesmoke" => [245; 3],
        "gainsboro" => [220; 3],
        "darkblue" => [0, 0, 139],
        "darkgreen" => [0, 100, 0],
        "darkred" => [139, 0, 0],
        "darkgray" | "darkgrey" => [169; 3],
        "darkorange" => [255, 140, 0],
        "lightblue" => [173, 216, 230],
        "lightgreen" => [144, 238, 144],
        "lightgray" | "lightgrey" => [211; 3],
        "lightyellow" => [255, 255, 224],
        "mediumblue" => [0, 0, 205],
        "mediumpurple" => [147, 112, 219],
        _ => return None,
    })
}

const COLORS: &[&str] = &["srgbClr", "schemeClr", "sysClr", "prstClr", "scrgbClr", "hslClr"];

impl<'t> Palette<'t> {
    pub fn scheme(&self, name: &str) -> Option<Rgb> {
        let name = self.map.get(name).map_or(name, String::as_str);
        let usual = match name {
            "tx1" => "dk1",
            "bg1" => "lt1",
            "tx2" => "dk2",
            "bg2" => "lt2",
            n => n,
        };
        self.theme.and_then(|t| t.colors.get(usual)).copied().or(match usual {
            "dk1" => Some([0; 3]),
            "lt1" => Some([255; 3]),
            _ => None,
        })
    }

    /// The colour inside an element, such as `solidFill`.
    pub fn inside(&self, n: Node) -> Option<Ink> {
        elements(n).find(|c| COLORS.contains(&c.tag_name().name())).and_then(|c| self.ink(c))
    }

    /// The colour that an element states, with its changes.
    pub fn ink(&self, n: Node) -> Option<Ink> {
        let val = attr(n, "val");
        let mut alpha = 1.0;
        let rgb = match n.tag_name().name() {
            "srgbClr" => parse_color(val?)?,
            "sysClr" => attr(n, "lastClr").and_then(parse_color).unwrap_or(if val == Some("window") { [255; 3] } else { [0; 3] }),
            "prstClr" => named(val?)?,
            "schemeClr" if val == Some("phClr") => {
                let (c, a) = self.given?;
                alpha = a;
                c
            }
            "schemeClr" => self.scheme(val?)?,
            "scrgbClr" => ["r", "g", "b"].map(|k| (gamma(share(attr(n, k)).unwrap_or(0.0).clamp(0.0, 1.0)) * 255.0 + 0.5) as u8),
            "hslClr" => from_hsl([number(attr(n, "hue")).unwrap_or(0.0) / 21_600_000.0, share(attr(n, "sat")).unwrap_or(0.0), share(attr(n, "lum")).unwrap_or(0.0)]).map(|c| (c.clamp(0.0, 1.0) * 255.0 + 0.5) as u8),
            _ => return None,
        };
        let mut c = rgb.map(|c| c as f32 / 255.0);
        for m in elements(n) {
            let v = share(attr(m, "val")).unwrap_or(0.0);
            let turn = number(attr(m, "val")).unwrap_or(0.0) / 21_600_000.0;
            let mut hsl = |f: &dyn Fn([f32; 3]) -> [f32; 3]| {
                let [h, s, l] = f(to_hsl(c));
                c = from_hsl([h, s.clamp(0.0, 1.0), l.clamp(0.0, 1.0)]);
            };
            match m.tag_name().name() {
                "lumMod" => hsl(&|[h, s, l]| [h, s, l * v]),
                "lumOff" => hsl(&|[h, s, l]| [h, s, l + v]),
                "lum" => hsl(&|[h, s, _]| [h, s, v]),
                "satMod" => hsl(&|[h, s, l]| [h, s * v, l]),
                "satOff" => hsl(&|[h, s, l]| [h, s + v, l]),
                "sat" => hsl(&|[h, _, l]| [h, v, l]),
                "hueMod" => hsl(&|[h, s, l]| [h * v, s, l]),
                "hueOff" => hsl(&|[h, s, l]| [h + turn, s, l]),
                "comp" => hsl(&|[h, s, l]| [h + 0.5, s, l]),
                "shade" => c = c.map(|c| gamma(linear(c) * v)),
                "tint" => c = c.map(|c| gamma(1.0 - (1.0 - linear(c)) * v)),
                "inv" => c = c.map(|c| gamma(1.0 - linear(c))),
                "gray" => c = [c[0] * 0.299 + c[1] * 0.587 + c[2] * 0.114; 3],
                "alpha" => alpha = v,
                "alphaMod" => alpha *= v,
                "alphaOff" => alpha += v,
                _ => {}
            }
            c = c.map(|c| if c.is_finite() { c.clamp(0.0, 1.0) } else { 0.0 });
        }
        Some((c.map(|c| (c * 255.0 + 0.5) as u8), alpha.clamp(0.0, 1.0)))
    }

    /// The filling stated by an element that holds one, or that is one.
    pub fn filling(&self, n: Node, group: Option<&Filling>) -> Option<Filling> {
        let known = |n: &Node| matches!(n.tag_name().name(), "noFill" | "solidFill" | "gradFill" | "blipFill" | "pattFill" | "grpFill");
        let f = if known(&n) { n } else { elements(n).find(known)? };
        Some(match f.tag_name().name() {
            "noFill" => Filling::Nothing,
            "solidFill" => self.inside(f).map(|(c, a)| Filling::Paint(Paint::Flat(c, a)))?,
            "gradFill" => Filling::Paint(self.gradient(f)?),
            "pattFill" => {
                let side = |k: &str, d: Rgb| child(f, k).and_then(|c| self.inside(c)).unwrap_or((d, 1.0));
                let ((a, x), (b, _)) = (side("fgClr", [0; 3]), side("bgClr", [255; 3]));
                // A pattern is seen from afar as a tint.
                let part = attr(f, "prst").and_then(|p| p.strip_prefix("pct")).and_then(|p| number(Some(p))).unwrap_or(35.0) / 100.0;
                Filling::Paint(Paint::Flat([0, 1, 2].map(|i| (a[i] as f32 * part + b[i] as f32 * (1.0 - part)) as u8), x))
            }
            "blipFill" => self.picture(f).map_or(Filling::Nothing, Filling::Picture),
            _ => group.cloned().unwrap_or(Filling::Nothing),
        })
    }

    fn gradient(&self, g: Node) -> Option<Paint> {
        let mut stops: Vec<(f32, Rgb, f32)> =
            child(g, "gsLst").iter().flat_map(|l| elements(*l)).filter_map(|s| self.inside(s).map(|(c, a)| (share(attr(s, "pos")).unwrap_or(0.0).clamp(0.0, 1.0), c, a))).collect();
        stops.sort_by(|a, b| a.0.total_cmp(&b.0));
        match stops.as_slice() {
            [] => return None,
            [(_, c, a)] => return Some(Paint::Flat(*c, *a)),
            _ => {}
        }
        if let Some(p) = child(g, "path") {
            let to = child(p, "fillToRect");
            let side = |k: &str| to.and_then(|t| share(attr(t, k))).unwrap_or(0.0);
            let middle = |a: f32, b: f32| ((a + 1.0 - b) / 2.0).clamp(0.0, 1.0);
            return Some(Paint::Round((middle(side("l"), side("r")), middle(side("t"), side("b"))), stops));
        }
        let angle = child(g, "lin").and_then(|l| number(attr(l, "ang"))).unwrap_or(0.0) / 60000.0;
        Some(Paint::Blend(angle, stops))
    }

    /// The picture of a `blipFill`. What is hidden is told as parts of the whole picture.
    pub fn picture(&self, n: Node) -> Option<Fill> {
        let blip = child(n, "blip")?;
        let stretch = child(n, "stretch");
        let (src, to) = (sides(child(n, "srcRect")), sides(stretch.and_then(|s| child(s, "fillRect"))));
        // The visible part of the picture covers the shape less its margins.
        let along = |s0: f32, s1: f32, m0: f32, m1: f32| {
            let whole = (1.0 - m0 - m1).max(0.01) / (1.0 - s0 - s1).max(0.01);
            let start = s0 - m0 / whole;
            (start, 1.0 - start - 1.0 / whole)
        };
        let ((l, r), (t, b)) = (along(src[3], src[1], to[3], to[1]), along(src[0], src[2], to[0], to[2]));
        let tile = match child(n, "tile") {
            Some(t) => Some([share(attr(t, "sx")).unwrap_or(1.0), share(attr(t, "sy")).unwrap_or(1.0), emu(attr(t, "tx")).unwrap_or(0.0), emu(attr(t, "ty")).unwrap_or(0.0)]),
            None => stretch.is_none().then_some([1.0, 1.0, 0.0, 0.0]),
        };
        let opacity = child(blip, "alphaModFix").and_then(|a| share(attr(a, "amt"))).unwrap_or(1.0);
        let tints = elements(blip)
            .filter_map(|e| match e.tag_name().name() {
                "duotone" => {
                    let mut c = elements(e).filter_map(|c| self.ink(c));
                    Some(Tint::Two(c.next()?, c.next()?))
                }
                "grayscl" => Some(Tint::Gray),
                "lum" => {
                    let part = |k: &str| share(attr(e, k)).unwrap_or(0.0).clamp(-1.0, 1.0);
                    Some(Tint::Light(part("bright"), part("contrast"))).filter(|t| *t != Tint::Light(0.0, 0.0))
                }
                _ => None,
            })
            .collect();
        Some(Fill { from: Source::Here(attr(blip, "embed")?.to_string()), crop: [t, r, b, l], opacity, tile, tints })
    }

    /// The filling that a style of the theme gives: a place in its lists and a colour.
    pub fn styled(&self, n: Node) -> Option<Filling> {
        let idx = attr(n, "idx")?.parse::<usize>().ok()?;
        let theme = self.theme?;
        let with = Palette { given: self.inside(n), ..self.clone() };
        let f = match idx {
            0 | 1000 => return Some(Filling::Nothing),
            1..1000 => theme.fills.get(idx - 1),
            _ => theme.backs.get(idx - 1001),
        };
        let mut found = f.and_then(|f| with.filling(*f, None)).or_else(|| with.given.map(|(c, a)| Filling::Paint(Paint::Flat(c, a))))?;
        if let Filling::Picture(p) = &mut found
            && let Source::Here(id) = &p.from
        {
            p.from = Source::Theme(id.clone());
        }
        Some(found)
    }

    /// The outline stated by `ln`, over the one of the style.
    pub fn border(&self, ln: Option<Node>, style: Option<Node>) -> Option<Border> {
        let idx = style.and_then(|s| attr(s, "idx")).and_then(|i| i.parse::<usize>().ok()).unwrap_or(0);
        let base = idx.checked_sub(1).and_then(|i| self.theme?.lines.get(i).copied());
        let with = Palette { given: style.and_then(|s| self.inside(s)), ..self.clone() };
        let color = |n: Node, p: &Palette| match p.filling(n, None)? {
            Filling::Paint(Paint::Flat(c, a)) => Some(Some((c, a))),
            Filling::Paint(Paint::Blend(_, s) | Paint::Round(_, s)) => Some(s.first().map(|s| (s.1, s.2))),
            _ => Some(None),
        };
        let (rgb, alpha) = ln.and_then(|l| color(l, self)).or_else(|| base.and_then(|b| color(b, &with))).flatten()?;
        let width = ln.and_then(|l| emu(attr(l, "w"))).or_else(|| base.and_then(|b| emu(attr(b, "w")))).unwrap_or(0.75);
        let dash = ln.and_then(|l| child(l, "prstDash")).and_then(|d| attr(d, "val")).unwrap_or("solid");
        (alpha > 0.05).then_some(Border {
            width: width.clamp(0.1, 100.0),
            space: 0.0,
            color: rgb,
            kind: match dash {
                "solid" => BorderKind::Single,
                "dot" | "sysDot" => BorderKind::Dotted,
                _ => BorderKind::Dashed,
            },
        })
    }
}

/// Top, right, bottom and left of a rectangle given as parts of another.
fn sides(n: Option<Node>) -> [f32; 4] {
    ["t", "r", "b", "l"].map(|k| n.and_then(|n| share(attr(n, k))).unwrap_or(0.0).clamp(-10.0, 0.99))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ink(xml: &str) -> Ink {
        let t = roxmltree::Document::parse(xml).unwrap();
        Palette::default().ink(t.root_element()).unwrap()
    }

    #[test]
    fn colours_change_as_in_office() {
        assert_eq!(ink(r#"<srgbClr val="4472C4"><lumMod val="75000"/></srgbClr>"#).0, [47, 85, 151]);
        assert_eq!(ink(r#"<srgbClr val="4472C4"><lumMod val="20000"/><lumOff val="80000"/></srgbClr>"#).0, [218, 227, 243]);
        assert_eq!(ink(r#"<prstClr val="dkBlue"><alpha val="50%"/></prstClr>"#), ([0, 0, 139], 0.5));
        assert_eq!(ink(r#"<sysClr val="window"/>"#).0, [255; 3]);
    }

    #[test]
    fn a_picture_may_be_cut_or_stand_inside() {
        let read = |x: &str| {
            let t = roxmltree::Document::parse(x).unwrap();
            Palette::default().picture(t.root_element()).unwrap().crop
        };
        let cut = read(r#"<f><blip embed="a"/><srcRect l="10000" r="20000"/><stretch><fillRect/></stretch></f>"#);
        assert!((cut[3] - 0.1).abs() < 1e-5 && (cut[1] - 0.2).abs() < 1e-5);
        let inside = read(r#"<f><blip embed="a"/><stretch><fillRect l="25000" r="25000"/></stretch></f>"#);
        assert!((inside[3] + 0.5).abs() < 1e-5 && (inside[1] + 0.5).abs() < 1e-5);
    }
}
