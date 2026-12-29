//! From the file to what stands on each slide.
//!
//! A slide takes from its layout, the layout from its master, and the master from the theme.

use super::place::{Cell, Part, Sheet, Text, What};
use super::text::Setting;
use super::tint;
use super::theme::{Fill, Filling, Palette, Source, Theme, emu, number, on, share};
use crate::doc::Picture;
use crate::doc::xml::{self, Package, attr, child, elements};
use crate::word::geometry;
use crate::word::model::{Doc, Outline, VAlign};
use crate::{Result, invalid};
use roxmltree::Node;
use std::collections::HashMap;
use std::rc::Rc;

/// The relations of a part: where they lead, and of what kind.
#[derive(Default)]
struct Links {
    parts: HashMap<String, String>,
    kinds: Vec<(String, String)>,
    /// Addresses outside the file.
    web: HashMap<String, String>,
}

impl Links {
    fn of(&self, kind: &str) -> Option<&String> {
        self.kinds.iter().find(|k| k.0 == kind).map(|k| &k.1)
    }
}

/// The parts read so far, by name, with their relations.
type Files = HashMap<String, (String, Links)>;
type Trees<'a> = HashMap<&'a str, roxmltree::Document<'a>>;

fn load(pkg: &mut Package, files: &mut Files, name: &str) {
    if files.contains_key(name) {
        return;
    }
    let Some(text) = pkg.text(name) else { return };
    let mut links = Links::default();
    let (dir, file) = name.rsplit_once('/').unwrap_or(("", name));
    if let Some(s) = pkg.text(&format!("{dir}/_rels/{file}.rels"))
        && let Ok(t) = xml::parse(&s)
    {
        for n in elements(t.root_element()) {
            let (Some(id), Some(target)) = (attr(n, "Id"), attr(n, "Target")) else { continue };
            if attr(n, "TargetMode") == Some("External") {
                links.web.insert(id.into(), target.into());
                continue;
            }
            let path = xml::resolve(name, target);
            let kind = attr(n, "Type").and_then(|t| t.rsplit('/').next()).unwrap_or("");
            links.kinds.push((kind.into(), path.clone()));
            links.parts.insert(id.into(), path);
        }
    }
    files.insert(name.into(), (text, links));
}

/// The names of the slides, in order, hidden ones included.
fn order(files: &Files, main: &str) -> Result<Vec<String>> {
    let (text, links) = files.get(main).ok_or_else(|| invalid("not a PowerPoint file"))?;
    let tree = xml::parse(text)?;
    let ids = tree.descendants().filter(|n| n.tag_name().name() == "sldId");
    let ids = ids.filter_map(|n| n.attributes().find(|a| a.name() == "id" && a.namespace().is_some()).map(|a| a.value().to_string()));
    Ok(ids.filter_map(|id| links.parts.get(&id).cloned()).collect())
}

pub fn read(data: Vec<u8>) -> Result<(Doc, Vec<Sheet>)> {
    let mut pkg = Package::open(data)?;
    let main = "ppt/presentation.xml";
    let mut files = Files::new();
    load(&mut pkg, &mut files, main);
    let names = order(&files, main)?;
    for n in &names {
        // Each part names the next: layout, master, theme.
        let mut at = n.clone();
        load(&mut pkg, &mut files, &at);
        for kind in ["slideLayout", "slideMaster", "theme"] {
            let Some(next) = files.get(&at).and_then(|f| f.1.of(kind)).cloned() else { break };
            load(&mut pkg, &mut files, &next);
            at = next;
        }
    }
    // A damaged part is left out: what depends on it does without.
    let trees: Trees = files.iter().filter_map(|(k, v)| Some((k.as_str(), xml::parse(&v.0).ok()?))).collect();
    let themes: HashMap<&str, Theme> = trees.iter().filter(|(_, t)| t.root_element().tag_name().name() == "theme").map(|(k, t)| (*k, Theme::new(t.root_element(), k))).collect();
    let root = trees.get(main).ok_or_else(|| invalid("not a PowerPoint file"))?.root_element();
    let side = |k: &str, d: f32| child(root, "sldSz").and_then(|s| emu(attr(s, k))).filter(|v| *v >= 1.0).map_or(d, |v| v.clamp(20.0, 14_400.0));
    let mut r = Reader { pkg, files: &files, images: Vec::new(), dots: Vec::new(), loaded: HashMap::new(), lost: crate::Lost::default(), w: side("cx", 720.0), h: side("cy", 540.0) };
    let first = number(attr(root, "firstSlideNum")).unwrap_or(1.0).max(0.0) as u32;
    let mut sheets = Vec::new();
    for (i, name) in names.iter().enumerate() {
        let Some(slide) = trees.get(name.as_str()).map(|t| t.root_element()) else { continue };
        if attr(slide, "show").is_some_and(|v| !on(Some(v))) {
            continue;
        }
        let up = |name: &str, kind: &str| files.get(name).and_then(|f| f.1.of(kind)).map(String::as_str);
        let layout = up(name, "slideLayout");
        let master = layout.and_then(|l| up(l, "slideMaster"));
        let theme = master.and_then(|m| up(m, "theme")).and_then(|t| themes.get(t));
        let layer = |n: Option<&'_ str>| n.and_then(|n| Some(Layer { root: trees.get(n)?.root_element(), links: &files.get(n)?.1 }));
        let layers = Layers { slide: Layer { root: slide, links: &files[name].1 }, layout: layer(layout), master: layer(master), presentation: root };
        sheets.push(r.sheet(&layers, theme, first.saturating_add(i as u32)));
    }
    if sheets.is_empty() {
        return Err(invalid("no slide to show"));
    }
    let mut doc = Doc { compat: 12, tab: 72.0, add_up: true, ..Default::default() };
    if let Some(s) = r.pkg.text("docProps/core.xml")
        && let Ok(t) = xml::parse(&s)
    {
        for n in elements(t.root_element()) {
            let v = n.text().map(|s| s.trim().to_string()).filter(|s| !s.is_empty());
            match n.tag_name().name() {
                "title" => doc.title = v,
                "creator" => doc.author = v,
                "language" => doc.lang = v,
                _ => {}
            }
        }
    }
    doc.images = r.images;
    doc.lost = r.lost;
    Ok((doc, sheets))
}

#[derive(Clone, Copy)]
struct Layer<'a> {
    root: Node<'a, 'a>,
    links: &'a Links,
}

struct Layers<'a> {
    slide: Layer<'a>,
    layout: Option<Layer<'a>>,
    master: Option<Layer<'a>>,
    presentation: Node<'a, 'a>,
}

/// What a shape needs to know of the slide it stands on.
struct Scene<'s, 'a> {
    layers: &'s Layers<'a>,
    /// The part that is being read.
    layer: Layer<'a>,
    palette: Palette<'s>,
    back: &'s Filling,
    number: u32,
}

/// A rectangle by its middle, with its turn in degrees and its mirrors.
#[derive(Clone, Copy)]
struct Frame {
    cx: f32,
    cy: f32,
    w: f32,
    h: f32,
    turn: f32,
    mirror: (bool, bool),
}

/// A group: where it stands, and the rectangle that its parts are measured in.
#[derive(Clone)]
struct Group {
    frame: Frame,
    inner: [f32; 4],
    fill: Option<Filling>,
}

impl Frame {
    fn read(x: Node) -> Option<Frame> {
        let (off, ext) = (child(x, "off")?, child(x, "ext")?);
        let (w, h) = (emu(attr(ext, "cx"))?.max(0.0), emu(attr(ext, "cy"))?.max(0.0));
        let turn = number(attr(x, "rot")).unwrap_or(0.0) / 60000.0 % 360.0;
        Some(Frame { cx: emu(attr(off, "x"))? + w / 2.0, cy: emu(attr(off, "y"))? + h / 2.0, w, h, turn, mirror: (on(attr(x, "flipH")), on(attr(x, "flipV"))) })
    }

    /// The same rectangle seen from outside the group.
    fn out_of(mut self, g: &Group) -> Frame {
        let [x, y, w, h] = g.inner;
        let (kx, ky) = (if w > 0.0 { g.frame.w / w } else { 1.0 }, if h > 0.0 { g.frame.h / h } else { 1.0 });
        // From the middle of the group.
        let (mut dx, mut dy) = ((self.cx - x - w / 2.0) * kx, (self.cy - y - h / 2.0) * ky);
        // On its side, a shape is stretched the other way.
        let side = (45.0..135.0).contains(&self.turn.rem_euclid(180.0));
        (self.w, self.h) = if side { (self.w * ky, self.h * kx) } else { (self.w * kx, self.h * ky) };
        if g.frame.mirror.0 {
            dx = -dx;
            self.mirror.0 ^= true;
            self.turn = -self.turn;
        }
        if g.frame.mirror.1 {
            dy = -dy;
            self.mirror.1 ^= true;
            self.turn = -self.turn;
        }
        let (sin, cos) = g.frame.turn.to_radians().sin_cos();
        self.cx = g.frame.cx + dx * cos - dy * sin;
        self.cy = g.frame.cy + dx * sin + dy * cos;
        self.turn += g.frame.turn;
        self
    }

    fn part(self, what: What, text: Option<Text>) -> Part {
        Part { x: self.cx - self.w / 2.0, y: self.cy - self.h / 2.0, w: self.w, h: self.h, turn: self.turn % 360.0, what, text }
    }
}

fn path<'a>(n: Node<'a, 'a>, names: &[&str]) -> Option<Node<'a, 'a>> {
    names.iter().try_fold(n, |n, k| child(n, k))
}

/// The place that a shape holds in its layout.
fn placeholder<'a>(sp: Node<'a, 'a>) -> Option<Node<'a, 'a>> {
    elements(sp).find(|n| n.tag_name().name().starts_with("nv")).and_then(|n| path(n, &["nvPr", "ph"]))
}

fn kind<'a>(ph: Node<'a, '_>) -> &'a str {
    match attr(ph, "type").unwrap_or("obj") {
        "ctrTitle" => "title",
        "subTitle" | "obj" => "body",
        k => k,
    }
}

/// The shape of a layer that a placeholder stands for, with the relations of that layer.
fn counterpart<'a>(layer: Option<Layer<'a>>, ph: Node, by_index: bool) -> Option<Layer<'a>> {
    let layer = layer?;
    let tree = path(layer.root, &["cSld", "spTree"])?;
    let all = || tree.descendants().filter_map(|n| Some((n, placeholder(n)?)));
    let index = |p: Node| attr(p, "idx").unwrap_or("0").to_string();
    let same = |p: Node| kind(p) == kind(ph);
    let own = index(ph);
    let exact = || all().find(|(_, p)| index(*p) == own && (same(*p) || own != "0"));
    by_index.then(exact).flatten().or_else(|| all().find(|(_, p)| same(*p))).or_else(|| all().find(|(_, p)| !by_index && kind(*p) == "body" && !matches!(kind(ph), "title" | "dt" | "ftr" | "sldNum"))).map(|f| Layer { root: f.0, ..layer })
}

struct Reader<'f> {
    pkg: Package,
    files: &'f Files,
    images: Vec<Picture>,
    /// Dots per inch of each picture.
    dots: Vec<f32>,
    loaded: HashMap<String, Option<usize>>,
    lost: crate::Lost,
    w: f32,
    h: f32,
}

impl Reader<'_> {
    /// Follows the relation of a picture from the part that states it. Without its picture, nothing is left.
    fn settle(&self, f: Filling, links: &Links, theme: Option<&Theme>) -> Filling {
        let Filling::Picture(p) = f else { return f };
        let part = match &p.from {
            Source::Here(id) => links.parts.get(id),
            Source::Theme(id) => theme.and_then(|t| self.files.get(&t.part)).and_then(|f| f.1.parts.get(id)),
            Source::Part(_) => return Filling::Picture(p),
        };
        part.map_or(Filling::Nothing, |n| Filling::Picture(Fill { from: Source::Part(n.clone()), ..p }))
    }

    fn image(&mut self, fill: &Fill) -> Option<usize> {
        let Source::Part(path) = &fill.from else { return None };
        // The same picture may be there in several colours.
        let key = if fill.tints.is_empty() { path.clone() } else { format!("{path} {:?}", fill.tints) };
        if let Some(i) = self.loaded.get(&key) {
            return *i;
        }
        let found = self.pkg.bytes(path).and_then(Picture::load).map(|p| {
            self.dots.push(tint::density(&p.data).unwrap_or(96.0));
            self.images.push(tint::apply(p, &fill.tints));
            self.images.len() - 1
        });
        self.loaded.insert(key, found);
        found
    }

    fn sheet<'a>(&mut self, layers: &Layers<'a>, theme: Option<&Theme<'a>>, number: u32) -> Sheet {
        let mut parts = Vec::new();
        let palette = |over: &[Option<Layer>]| {
            let mut map = HashMap::new();
            let mut lay = |n: Option<Node>| {
                if let Some(n) = n {
                    map.extend(n.attributes().map(|a| (a.name().to_string(), a.value().to_string())));
                }
            };
            lay(layers.master.and_then(|m| child(m.root, "clrMap")));
            for l in over.iter().flatten() {
                lay(path(l.root, &["clrMapOvr", "overrideClrMapping"]));
            }
            Palette { theme, map, given: None }
        };
        let slide = palette(&[layers.layout, Some(layers.slide)]);
        // The first background found, from the slide up.
        let mut back = Filling::Nothing;
        for l in [Some(layers.slide), layers.layout, layers.master].into_iter().flatten() {
            let Some(bg) = path(l.root, &["cSld", "bg"]) else { continue };
            let found = child(bg, "bgPr").and_then(|b| slide.filling(b, None)).or_else(|| child(bg, "bgRef").and_then(|b| slide.styled(b)));
            if let Some(f) = found {
                back = self.settle(f, l.links, theme);
                let whole = Frame { cx: self.w / 2.0, cy: self.h / 2.0, w: self.w, h: self.h, turn: 0.0, mirror: (false, false) };
                if let Some(w) = self.filled(&back, geometry::preset("rect", None, self.w, self.h), whole.mirror) {
                    parts.push(whole.part(w, None));
                }
                break;
            }
        }
        let shows = |l: Option<Layer>| l.is_none_or(|l| attr(l.root, "showMasterSp").is_none_or(|v| on(Some(v))));
        let above = [(layers.master, shows(Some(layers.slide)) && shows(layers.layout), 0), (layers.layout, shows(Some(layers.slide)), 1), (Some(layers.slide), true, 2)];
        for (layer, seen, rank) in above {
            let Some(layer) = layer.filter(|_| seen) else { continue };
            let palette = match rank {
                0 => palette(&[]),
                1 => palette(&[layers.layout]),
                _ => slide.clone(),
            };
            let scene = Scene { layers, layer, palette, back: &back, number };
            if let Some(tree) = path(layer.root, &["cSld", "spTree"]) {
                self.tree(tree, &scene, &mut Vec::new(), rank == 2, &mut parts);
            }
        }
        Sheet { w: self.w, h: self.h, parts }
    }

    fn tree<'a>(&mut self, tree: Node<'a, 'a>, s: &Scene<'_, 'a>, groups: &mut Vec<Group>, own: bool, out: &mut Vec<Part>) {
        for mut n in elements(tree) {
            if n.tag_name().name() == "AlternateContent" {
                // The drawing for older programs only asks for what they know.
                let list = child(n, "Fallback").filter(|f| elements(*f).next().is_some()).or_else(|| child(n, "Choice"));
                match list.and_then(|l| elements(l).next()) {
                    Some(c) => n = c,
                    None => continue,
                }
            }
            let hidden = elements(n).find(|c| c.tag_name().name().starts_with("nv")).and_then(|c| child(c, "cNvPr")).is_some_and(|c| on(attr(c, "hidden")));
            // The placeholders of a layout only show where text goes.
            if hidden || !own && placeholder(n).is_some() {
                continue;
            }
            match n.tag_name().name() {
                "grpSp" if groups.len() < 32 => {
                    let pr = child(n, "grpSpPr");
                    let x = pr.and_then(|p| child(p, "xfrm"));
                    let fill = pr.and_then(|p| s.palette.filling(p, groups.last().and_then(|g| g.fill.as_ref()))).map(|f| self.settle(f, s.layer.links, s.palette.theme));
                    let frame = x.and_then(Frame::read);
                    let g = |tag: &str, k: &str| x.and_then(|x| child(x, tag)).and_then(|e| emu(attr(e, k)));
                    let inner = frame.map(|f| [g("chOff", "x").unwrap_or(f.cx - f.w / 2.0), g("chOff", "y").unwrap_or(f.cy - f.h / 2.0), g("chExt", "cx").unwrap_or(f.w), g("chExt", "cy").unwrap_or(f.h)]);
                    // Without a place of its own, a group changes nothing.
                    let still = Frame { cx: 0.0, cy: 0.0, w: 0.0, h: 0.0, turn: 0.0, mirror: (false, false) };
                    groups.push(Group { frame: frame.unwrap_or(still), inner: inner.unwrap_or_default(), fill });
                    self.tree(n, s, groups, own, out);
                    groups.pop();
                }
                "sp" => {
                    self.lost.skip(n);
                    out.extend(self.shape(n, s, groups));
                }
                "pic" => out.extend(self.pic(n, s, groups)),
                "graphicFrame" => {
                    self.lost.skip(n);
                    out.extend(self.frame(n, s, groups));
                }
                _ => {}
            }
        }
    }

    /// The background as it shows through a shape: a picture stays at its place on the slide.
    fn behind(&self, back: &Filling, f: &Frame) -> Filling {
        let mut back = back.clone();
        if let Filling::Picture(p) = &mut back {
            let (x, y) = (f.cx - f.w / 2.0, f.cy - f.h / 2.0);
            if let Some(t) = &mut p.tile {
                (t[2], t[3]) = (t[2] - x, t[3] - y);
            } else {
                // The hidden parts of the picture, before and after what the shape covers.
                let along = |start: f32, end: f32, slide: f32, at: f32, len: f32| {
                    let whole = slide / (1.0 - start - end).max(0.01);
                    let first = start + at / whole;
                    (first, 1.0 - first - len / whole)
                };
                let [t, r, b, l] = p.crop;
                let ((l, r), (t, b)) = (along(l, r, self.w, x, f.w), along(t, b, self.h, y, f.h));
                p.crop = [t, r, b, l];
            }
        }
        back
    }

    /// What a filling draws inside an outline.
    fn filled(&mut self, f: &Filling, outline: Outline, mirror: (bool, bool)) -> Option<What> {
        match f {
            Filling::Nothing => None,
            Filling::Paint(p) => Some(What::Shape { outline: Rc::new(outline), fill: Some(Rc::new(p.clone())), line: None }),
            Filling::Picture(p) => {
                let id = self.image(p)?;
                let mut p = p.clone();
                if let Some(t) = &mut p.tile {
                    let k = 96.0 / self.dots[id];
                    (t[0], t[1]) = (t[0] * k, t[1] * k);
                }
                Some(What::Picture { id, fill: p, outline: Rc::new(outline), mirror, line: None })
            }
        }
    }

    fn shape<'a>(&mut self, n: Node<'a, 'a>, s: &Scene<'_, 'a>, groups: &[Group]) -> Option<Part> {
        let ph = placeholder(n);
        // The shape, then those of the layout and of the master that it stands for.
        let mut chain = vec![Layer { root: n, ..s.layer }];
        if let Some(ph) = ph {
            let l = counterpart(s.layers.layout, ph, true);
            let of = l.and_then(|l| placeholder(l.root)).unwrap_or(ph);
            chain.extend(l);
            chain.extend(counterpart(s.layers.master, of, false));
        }
        let find = |names: &[&str]| chain.iter().find_map(|c| path(c.root, names));
        let frame = find(&["spPr", "xfrm"]).and_then(Frame::read);
        // Text without a place is not lost.
        let lost = Frame { cx: self.w / 2.0, cy: self.h / 2.0, w: self.w * 0.9, h: self.h * 0.9, turn: 0.0, mirror: (false, false) };
        let frame = groups.iter().rev().fold(frame.unwrap_or(lost), |f, g| f.out_of(g));
        let geo = find(&["spPr", "prstGeom"]);
        let name = geo.and_then(|g| attr(g, "prst")).unwrap_or("rect");
        let mut outline = find(&["spPr", "custGeom"]).and_then(|g| geometry::custom(g, frame.w, frame.h)).unwrap_or_else(|| geometry::preset(name, geo, frame.w, frame.h));
        if frame.mirror.0 {
            outline.mirror(frame.w);
        }
        if frame.mirror.1 {
            outline.flip(frame.h);
        }
        let group = groups.iter().rev().find_map(|g| g.fill.as_ref());
        // The shape comes first with its style, then what it stands for.
        let own = |c: &Layer| {
            let f = child(c.root, "spPr").and_then(|p| s.palette.filling(p, group)).or_else(|| child(child(c.root, "style")?, "fillRef").and_then(|f| s.palette.styled(f)))?;
            Some(self.settle(f, c.links, s.palette.theme))
        };
        let through = on(attr(n, "useBgFill"));
        let fill = if through { Some(self.behind(s.back, &frame)) } else { chain.iter().find_map(own) };
        let open = outline.open;
        let mirror = if through { (false, false) } else { frame.mirror };
        let mut what = fill.filter(|_| !open).and_then(|f| self.filled(&f, outline.clone(), mirror)).unwrap_or(What::Nothing);
        // Only text boxes have their outline so far.
        if ph.is_some() || path(n, &["nvSpPr", "cNvSpPr"]).is_some_and(|c| on(attr(c, "txBox"))) {
            let from = chain.iter().map(|c| (path(c.root, &["spPr", "ln"]), path(c.root, &["style", "lnRef"]))).find(|l| l.0.is_some() || l.1.is_some());
            let edge = from.and_then(|(ln, style)| s.palette.border(ln, style));
            match &mut what {
                What::Shape { line, .. } | What::Picture { line, .. } => *line = edge,
                w if edge.is_some() => *w = What::Shape { outline: Rc::new(outline), fill: None, line: edge },
                _ => {}
            }
        }
        let text = child(n, "txBody").and_then(|b| self.text(b, &chain, ph.map(|p| kind(p)), s, path(n, &["style", "fontRef"]), inside(name, geo, frame.w, frame.h), frame.mirror.1));
        (text.is_some() || !matches!(what, What::Nothing)).then(|| frame.part(what, text))
    }

    #[allow(clippy::too_many_arguments)]
    fn text<'a>(&self, body: Node<'a, 'a>, chain: &[Layer<'a>], ph: Option<&str>, s: &Scene<'_, 'a>, dress: Option<Node<'a, 'a>>, rect: [f32; 4], upside: bool) -> Option<Text> {
        let props: Vec<Node> = chain.iter().filter_map(|c| path(c.root, &["txBody", "bodyPr"])).collect();
        let get = |k: &str| props.iter().find_map(|p| attr(*p, k));
        let list = match ph {
            Some("title") => "titleStyle",
            None | Some("dt" | "ftr" | "sldNum" | "hdr") => "otherStyle",
            Some(_) => "bodyStyle",
        };
        let mut styles: Vec<Node> = Vec::new();
        styles.extend(s.layers.master.and_then(|m| path(m.root, &["txStyles", list])));
        if list == "otherStyle" {
            styles.extend(child(s.layers.presentation, "defaultTextStyle"));
        }
        let over = styles.len();
        styles.extend(chain.iter().rev().filter_map(|c| path(c.root, &["txBody", "lstStyle"])));
        let fit = child(props.first().copied()?, "normAutofit");
        // The first to say how the text fits decides.
        let fits = props.iter().find_map(|p| elements(*p).find(|n| n.tag_name().name().ends_with("utofit") || n.tag_name().name() == "spAutoFit")).is_some_and(|n| n.tag_name().name() == "normAutofit");
        let part = |k: &str| fit.and_then(|f| share(attr(f, k)));
        let shrink = (part("fontScale").unwrap_or(1.0).clamp(0.05, 1.0), part("lnSpcReduction").unwrap_or(0.0).clamp(0.0, 0.9));
        let set = Setting {
            palette: &s.palette,
            styles,
            shape: dress,
            over,
            color: None,
            shrink,
            wrap: get("wrap") != Some("none"),
            slide: s.number,
            links: &s.layer.links.web,
        };
        let items = set.read(body);
        if items.is_empty() {
            return None;
        }
        let edge = |k: &str, d: f32| get(k).and_then(|v| emu(Some(v))).unwrap_or(d);
        let inset = [edge("tIns", 3.6) + rect[0], edge("rIns", 7.2) + rect[1], edge("bIns", 3.6) + rect[2], edge("lIns", 7.2) + rect[3]];
        let turned = match get("vert") {
            Some("vert270") => 270.0,
            Some("vert" | "eaVert" | "wordArtVert" | "mongolianVert") => 90.0,
            _ if upside => 180.0,
            _ => 0.0,
        };
        let columns = get("numCol").and_then(|v| v.parse::<usize>().ok()).unwrap_or(1).clamp(1, 16);
        Some(Text {
            items,
            inset,
            valign: match get("anchor") {
                Some("ctr") => VAlign::Center,
                Some("b") => VAlign::Bottom,
                _ => VAlign::Top,
            },
            turned,
            spin: number(get("rot")).unwrap_or(0.0) / 60000.0 % 360.0,
            columns: (columns, edge("spcCol", 0.0).max(0.0)),
            fit: fits.then(|| (shrink, Default::default())),
        })
    }

    fn pic<'a>(&mut self, n: Node<'a, 'a>, s: &Scene<'_, 'a>, groups: &[Group]) -> Option<Part> {
        let pr = child(n, "spPr");
        let mut x = pr.and_then(|p| child(p, "xfrm")).and_then(Frame::read);
        if x.is_none()
            && let Some(ph) = placeholder(n)
        {
            let l = counterpart(s.layers.layout, ph, true);
            x = l.or_else(|| counterpart(s.layers.master, ph, false)).and_then(|l| path(l.root, &["spPr", "xfrm"])).and_then(Frame::read);
        }
        let frame = groups.iter().rev().fold(x?, |f, g| f.out_of(g));
        let fill = Fill { tile: None, ..s.palette.picture(child(n, "blipFill")?)? };
        let Filling::Picture(fill) = self.settle(Filling::Picture(fill), s.layer.links, None) else { return None };
        let id = self.image(&fill)?;
        let geo = pr.and_then(|p| child(p, "prstGeom"));
        let mut outline = pr
            .and_then(|p| child(p, "custGeom"))
            .and_then(|g| geometry::custom(g, frame.w, frame.h))
            .unwrap_or_else(|| geometry::preset(geo.and_then(|g| attr(g, "prst")).unwrap_or("rect"), geo, frame.w, frame.h));
        if frame.mirror.0 {
            outline.mirror(frame.w);
        }
        if frame.mirror.1 {
            outline.flip(frame.h);
        }
        let line = s.palette.border(pr.and_then(|p| child(p, "ln")), child(n, "style").and_then(|s| child(s, "lnRef")));
        Some(frame.part(What::Picture { id, fill, outline: Rc::new(outline), mirror: frame.mirror, line }, None))
    }

    /// A table, or the picture kept for an object of another program.
    fn frame<'a>(&mut self, n: Node<'a, 'a>, s: &Scene<'_, 'a>, groups: &[Group]) -> Option<Part> {
        let data = path(n, &["graphic", "graphicData"])?;
        let x = child(n, "xfrm").and_then(Frame::read);
        let Some(t) = child(data, "tbl") else {
            let pic = data.descendants().find(|n| n.tag_name().name() == "pic")?;
            let mut p = self.pic(pic, s, &[])?;
            if let Some(x) = x {
                let f = groups.iter().rev().fold(x, |f, g| f.out_of(g));
                (p.x, p.y, p.w, p.h) = (f.cx - f.w / 2.0, f.cy - f.h / 2.0, f.w, f.h);
                if let What::Picture { outline, .. } = &mut p.what {
                    *outline = Rc::new(geometry::preset("rect", None, f.w, f.h));
                }
            }
            return Some(p);
        };
        let frame = groups.iter().rev().fold(x?, |f, g| f.out_of(g));
        let cols: Vec<f32> = child(t, "tblGrid").iter().flat_map(|g| elements(*g)).filter(|c| c.tag_name().name() == "gridCol").map(|c| emu(attr(c, "w")).unwrap_or(0.0).max(0.0)).collect();
        let mut rows = Vec::new();
        for tr in elements(t).filter(|n| n.tag_name().name() == "tr") {
            let mut cells = Vec::new();
            for (column, tc) in elements(tr).filter(|n| n.tag_name().name() == "tc").take(cols.len()).enumerate() {
                if on(attr(tc, "hMerge")) || on(attr(tc, "vMerge")) {
                    continue;
                }
                let span = |k: &str| attr(tc, k).and_then(|v| v.parse::<usize>().ok()).unwrap_or(1).clamp(1, 1000);
                cells.push(Cell { column, span: (span("gridSpan"), span("rowSpan")), text: child(tc, "txBody").and_then(|b| self.cell(b, child(tc, "tcPr"), s)) });
            }
            rows.push((emu(attr(tr, "h")).unwrap_or(0.0).max(0.0), cells));
        }
        (!cols.is_empty() && !rows.is_empty()).then(|| frame.part(What::Table(cols, rows), None))
    }

    fn cell<'a>(&self, body: Node<'a, 'a>, pr: Option<Node>, s: &Scene<'_, 'a>) -> Option<Text> {
        let styles = child(s.layers.presentation, "defaultTextStyle").into_iter().collect::<Vec<_>>();
        // The fills of tables are not drawn yet: their text takes the colour made for the slide.
        let set = Setting { palette: &s.palette, over: styles.len(), styles, shape: None, color: s.palette.scheme("tx1"), shrink: (1.0, 0.0), wrap: true, slide: s.number, links: &s.layer.links.web };
        let items = set.read(body);
        let edge = |k: &str, d: f32| pr.and_then(|p| emu(attr(p, k))).unwrap_or(d);
        let valign = match pr.and_then(|p| attr(p, "anchor")) {
            Some("ctr") => VAlign::Center,
            Some("b") => VAlign::Bottom,
            _ => VAlign::Top,
        };
        let turned = match pr.and_then(|p| attr(p, "vert")) {
            Some("vert270") => 270.0,
            Some("vert" | "eaVert") => 90.0,
            _ => 0.0,
        };
        (!items.is_empty()).then(|| Text { items, inset: [edge("marT", 3.6), edge("marR", 7.2), edge("marB", 3.6), edge("marL", 7.2)], valign, turned, spin: 0.0, columns: (1, 0.0), fit: None })
    }
}

/// Room lost on each side by the text of a shape that is not a rectangle: top, right, bottom, left.
fn inside(name: &str, geo: Option<Node>, w: f32, h: f32) -> [f32; 4] {
    let adj = |k: &str, d: f32| {
        let list = geo.and_then(|g| child(g, "avLst"));
        let found = list.and_then(|l| elements(l).find(|g| attr(*g, "name") == Some(k))).and_then(|g| number(attr(g, "fmla")?.strip_prefix("val ")));
        found.map_or(d, |v| (v / 100_000.0).clamp(0.0, 1.0))
    };
    let s = w.min(h);
    // From a corner of a circle to the square inside it.
    let corner = 0.29289;
    match name {
        "ellipse" | "flowChartConnector" | "wedgeEllipseCallout" | "cloud" | "cloudCallout" => [h * corner / 2.0, w * corner / 2.0, h * corner / 2.0, w * corner / 2.0],
        "roundRect" | "wedgeRoundRectCallout" | "flowChartAlternateProcess" => [s * adj("adj", 0.16667).min(0.5) * corner; 4],
        "round2SameRect" => [s * adj("adj1", 0.16667).min(0.5) * corner; 4],
        "diamond" | "flowChartDecision" => [h / 4.0, w / 4.0, h / 4.0, w / 4.0],
        "triangle" => [h / 2.0, w * (1.0 - adj("adj", 0.5)) / 2.0, 0.0, w * adj("adj", 0.5) / 2.0],
        "rightArrow" | "leftArrow" | "leftRightArrow" => [h * (1.0 - adj("adj1", 0.5)) / 2.0, 0.0, h * (1.0 - adj("adj1", 0.5)) / 2.0, 0.0],
        "downArrow" | "upArrow" | "upDownArrow" => [0.0, w * (1.0 - adj("adj1", 0.5)) / 2.0, 0.0, w * (1.0 - adj("adj1", 0.5)) / 2.0],
        "homePlate" => [0.0, s * adj("adj", 0.5) / 2.0, 0.0, 0.0],
        "chevron" => [0.0, s * adj("adj", 0.5), 0.0, s * adj("adj", 0.5)].map(|v| v.min(w * 0.45)),
        "hexagon" => [h / 8.0, w / 8.0, h / 8.0, w / 8.0],
        "octagon" => [s * adj("adj", 0.29289) / 2.0; 4],
        "can" => [s * adj("adj", 0.25) / 2.0, 0.0, 0.0, 0.0],
        _ => [0.0; 4],
    }
}
