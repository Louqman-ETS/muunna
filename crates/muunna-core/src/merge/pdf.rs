//! Several PDF files in one. The pages are taken as they are, never drawn again: text, fonts,
//! links, bookmarks, layers, forms and reading order follow.

use crate::{Error, Result, invalid};
use lopdf::{Dictionary, Document, Object, ObjectId, StringFormat};
use std::collections::{HashMap, HashSet};

type Stop<'a> = &'a (dyn Fn() -> bool + Sync);

/// A document, and the name shown for it in the bookmarks.
pub struct Part<'a> {
    pub name: String,
    pub file: &'a std::path::Path,
    pub data: Vec<u8>,
}

/// What the new catalog is made from.
#[derive(Default)]
struct Whole {
    objects: std::collections::BTreeMap<ObjectId, Object>,
    next: u32,
    version: String,
    pages: Vec<(ObjectId, usize)>,
    bookmarks: Vec<Bookmark>,
    labels: Vec<Option<Vec<(i64, Object)>>>,
    fields: Vec<Object>,
    field_names: HashSet<Vec<u8>>,
    form: Dictionary,
    layers: Layers,
    attached: Vec<(Vec<u8>, Object)>,
    structure: Vec<Object>,
    parents: Vec<(i64, Object)>,
    next_parent: i64,
    roles: Dictionary,
    classes: Dictionary,
    languages: Vec<Option<Object>>,
}

struct Bookmark {
    title: String,
    page: ObjectId,
    /// First, last and number of visible bookmarks the document has of its own.
    inside: Option<(ObjectId, ObjectId, i64)>,
}

#[derive(Default)]
struct Layers {
    all: Vec<Object>,
    lists: HashMap<&'static str, Vec<Object>>,
}

pub fn merge(parts: Vec<Part>, stop: Stop) -> Result<Vec<u8>> {
    let mut w = Whole { next: 1, version: "1.4".into(), ..Default::default() };
    let root = w.id();
    for (i, p) in parts.into_iter().enumerate() {
        if stop() {
            return Err(Error::Cancelled);
        }
        let file = p.file;
        w.take(p, root).map_err(|e| super::in_file(i, file, e))?;
    }
    if w.pages.is_empty() {
        return Err(invalid("no page"));
    }
    w.finish(root, stop)
}

fn load(data: &[u8]) -> Result<Document> {
    let doc = Document::load_mem(data).map_err(invalid)?;
    if doc.is_encrypted() || doc.was_encrypted() {
        return Err(Error::Encrypted);
    }
    Ok(doc)
}

fn text(s: &str) -> Object {
    if s.is_ascii() {
        return Object::String(s.into(), StringFormat::Literal);
    }
    let units = std::iter::once(0xfeff).chain(s.encode_utf16());
    Object::String(units.flat_map(u16::to_be_bytes).collect(), StringFormat::Hexadecimal)
}

fn dict<const N: usize>(entries: [(&str, Object); N]) -> Dictionary {
    entries.into_iter().fold(Dictionary::new(), |mut d, (k, v)| {
        d.set(k, v);
        d
    })
}

fn name(s: &str) -> Object {
    Object::Name(s.into())
}

/// A dictionary, written in place or elsewhere.
fn inner(doc: &Document, d: &Dictionary, key: &[u8]) -> Option<Dictionary> {
    d.get_deref(key, doc).ok()?.as_dict().ok().cloned()
}

fn list(doc: &Document, d: &Dictionary, key: &[u8]) -> Vec<Object> {
    d.get_deref(key, doc).ok().and_then(|a| a.as_array().ok()).cloned().unwrap_or_default()
}

/// Every pair of a tree of names or of numbers.
fn leaves(doc: &Document, tree: &Dictionary, key: &[u8], out: &mut Vec<(Object, Object)>, seen: &mut HashSet<ObjectId>) {
    let pairs = list(doc, tree, key);
    out.extend(pairs.chunks_exact(2).map(|p| (p[0].clone(), p[1].clone())));
    for kid in list(doc, tree, b"Kids") {
        if let Object::Reference(id) = kid
            && seen.insert(id)
            && let Ok(d) = doc.get_dictionary(id)
        {
            leaves(doc, d, key, out, seen);
        }
    }
}

fn tree(doc: &Document, d: &Dictionary, key: &[u8], kind: &[u8]) -> Vec<(Object, Object)> {
    let mut out = Vec::new();
    if let Some(t) = inner(doc, d, key) {
        leaves(doc, &t, kind, &mut out, &mut HashSet::new());
    }
    out
}

/// Visits each dictionary, those inside others included.
fn each_dict(o: &mut Object, f: &mut dyn FnMut(&mut Dictionary)) {
    match o {
        Object::Dictionary(d) => {
            f(d);
            d.iter_mut().for_each(|(_, v)| each_dict(v, f));
        }
        Object::Stream(s) => {
            f(&mut s.dict);
            s.dict.iter_mut().for_each(|(_, v)| each_dict(v, f));
        }
        Object::Array(a) => a.iter_mut().for_each(|v| each_dict(v, f)),
        _ => {}
    }
}

fn is_name(d: &Dictionary, key: &[u8], value: &[u8]) -> bool {
    d.get(key).and_then(Object::as_name).is_ok_and(|n| n == value)
}

impl Whole {
    fn id(&mut self) -> ObjectId {
        self.next += 1;
        (self.next - 1, 0)
    }

    fn put(&mut self, o: impl Into<Object>) -> Object {
        let id = self.id();
        self.objects.insert(id, o.into());
        Object::Reference(id)
    }

    fn take(&mut self, part: Part, root: ObjectId) -> Result<()> {
        let mut doc = load(&part.data)?;
        doc.renumber_objects_with(self.next);
        self.next = doc.max_id + 1;
        let order = doc.get_pages();
        // A page must never be left out without a word.
        if crate::pdf::open(part.data)?.pages().len() != order.len() {
            return Err(invalid("damaged page tree"));
        }
        let Some(first) = order.values().next().copied() else { return Err(invalid("no page")) };
        let catalog = doc.catalog().map_err(invalid)?.clone();
        let old_root = catalog.get(b"Pages").and_then(Object::as_reference).map_err(invalid)?;
        let version = catalog.get(b"Version").and_then(Object::as_name).ok().and_then(|v| String::from_utf8(v.to_vec()).ok());
        for v in [Some(doc.version.clone()), version].into_iter().flatten() {
            if v.len() == 3 && v > self.version {
                self.version = v;
            }
        }

        name_links(&mut doc, &catalog);
        unsign(&mut doc);
        let shift = self.next_parent;
        let tagged = self.structure(&mut doc, &catalog, shift);
        self.form(&mut doc, &catalog);
        self.layers(&doc, &catalog);

        if let Some(names) = inner(&doc, &catalog, b"Names") {
            for (key, file) in tree(&doc, &names, b"EmbeddedFiles", b"Names") {
                if let Object::String(k, _) = key {
                    self.attached.push((k, file));
                }
            }
        }
        let inside = inner(&doc, &catalog, b"Outlines").and_then(|o| {
            let (a, b) = (o.get(b"First").and_then(Object::as_reference).ok()?, o.get(b"Last").and_then(Object::as_reference).ok()?);
            Some((a, b, o.get(b"Count").and_then(Object::as_i64).unwrap_or(1).max(1)))
        });
        self.bookmarks.push(Bookmark { title: part.name, page: first, inside });
        let labels: Vec<(i64, Object)> = tree(&doc, &catalog, b"PageLabels", b"Nums").into_iter().filter_map(|(k, v)| Some((k.as_i64().ok()?, v))).collect();
        self.labels.push((!labels.is_empty()).then_some(labels));
        self.languages.push(catalog.get_deref(b"Lang", &doc).ok().cloned());

        // The page tree of the document hangs whole from the new one: its pages keep all they inherit.
        let tree = doc.get_dictionary_mut(old_root).map_err(invalid)?;
        tree.set("Type", name("Pages"));
        tree.set("Parent", Object::Reference(root));
        tree.set("Count", order.len() as i64);
        self.pages.push((old_root, order.len()));
        if !tagged {
            // Numbers that would now point into the structure of another document.
            for o in doc.objects.values_mut() {
                each_dict(o, &mut |d| {
                    d.remove(b"StructParents");
                    d.remove(b"StructParent");
                });
            }
        }
        self.objects.append(&mut doc.objects);
        Ok(())
    }

    /// The structure read aloud by screen readers. True if the document has one.
    fn structure(&mut self, doc: &mut Document, catalog: &Dictionary, shift: i64) -> bool {
        let Ok(id) = catalog.get(b"StructTreeRoot").and_then(Object::as_reference) else { return false };
        let Ok(top) = doc.get_dictionary(id).cloned() else { return false };
        let mut nums = Vec::new();
        if let Some(t) = inner(doc, &top, b"ParentTree") {
            leaves(doc, &t, b"Nums", &mut nums, &mut HashSet::new());
        }
        let mut most = shift;
        for (k, v) in nums {
            if let Ok(k) = k.as_i64()
                && (0..1 << 40).contains(&k)
            {
                most = most.max(shift + k + 1);
                self.parents.push((shift + k, v));
            }
        }
        for o in doc.objects.values_mut() {
            each_dict(o, &mut |d| {
                for key in ["StructParents", "StructParent"] {
                    if let Ok(k) = d.get(key.as_bytes()).and_then(Object::as_i64) {
                        d.set(key, k + shift);
                        most = most.max(shift + k + 1);
                    }
                }
            });
        }
        self.next_parent = most;
        for (key, all) in [(&b"RoleMap"[..], &mut self.roles), (b"ClassMap", &mut self.classes)] {
            for (k, v) in inner(doc, &top, key).unwrap_or_default().iter() {
                if !all.has(k) {
                    all.set(k.clone(), v.clone());
                }
            }
        }
        // The old top becomes a chapter of the new structure.
        let mut chapter = dict([("Type", name("StructElem")), ("S", name("Document"))]);
        if let Ok(k) = top.get(b"K") {
            chapter.set("K", k.clone());
        }
        doc.objects.insert(id, Object::Dictionary(chapter));
        self.structure.push(Object::Reference(id));
        true
    }

    fn form(&mut self, doc: &mut Document, catalog: &Dictionary) {
        let Some(form) = inner(doc, catalog, b"AcroForm") else { return };
        let fields = list(doc, &form, b"Fields");
        for f in &fields {
            let Object::Reference(id) = f else { continue };
            let Ok(d) = doc.get_dictionary_mut(*id) else { continue };
            let Ok(Object::String(old, kind)) = d.get(b"T").cloned() else { continue };
            // Two fields of the same name would always hold the same words.
            let mut new = old.clone();
            let mut n = 2;
            while !self.field_names.insert(new.clone()) {
                new = old.clone();
                for c in format!(" ({n})").encode_utf16() {
                    if old.starts_with(&[0xfe, 0xff]) { new.extend(c.to_be_bytes()) } else { new.push(c as u8) }
                }
                n += 1;
            }
            if new != old {
                d.set("T", Object::String(new, kind));
            }
        }
        self.fields.extend(fields);
        let whole = &mut self.form;
        for key in ["DA", "Q"] {
            if let Ok(v) = form.get(key.as_bytes())
                && !whole.has(key.as_bytes())
            {
                whole.set(key, v.clone());
            }
        }
        // Asks the reader to draw every field again, those of the other documents too: only
        // when some would stay empty without it.
        let bare = |o: &Object| o.as_dict().is_ok_and(|d| is_name(d, b"Subtype", b"Widget") && !d.has(b"AP"));
        if form.get_deref(b"NeedAppearances", doc).is_ok_and(|v| matches!(v, Object::Boolean(true))) && doc.objects.values().any(bare) {
            whole.set("NeedAppearances", true);
        }
        // Fonts and others used when a field is filled in.
        let mut resources = whole.get(b"DR").and_then(Object::as_dict).cloned().unwrap_or_default();
        for (kind, values) in inner(doc, &form, b"DR").unwrap_or_default().iter() {
            let values = doc.dereference(values).map(|v| v.1.clone()).unwrap_or(Object::Null);
            match (values, resources.get(kind).cloned()) {
                (Object::Dictionary(new), Ok(Object::Dictionary(mut old))) => {
                    for (k, v) in new.iter() {
                        if !old.has(k) {
                            old.set(k.clone(), v.clone());
                        }
                    }
                    resources.set(kind.clone(), old);
                }
                (Object::Null, _) | (_, Ok(_)) => {}
                (v, Err(_)) => resources.set(kind.clone(), v),
            }
        }
        if !resources.is_empty() {
            whole.set("DR", resources);
        }
    }

    fn layers(&mut self, doc: &Document, catalog: &Dictionary) {
        let Some(p) = inner(doc, catalog, b"OCProperties") else { return };
        let all = list(doc, &p, b"OCGs");
        let d = inner(doc, &p, b"D").unwrap_or_default();
        let mut hidden = list(doc, &d, b"OFF");
        if is_name(&d, b"BaseState", b"OFF") {
            let shown = list(doc, &d, b"ON");
            hidden = all.iter().filter(|l| !shown.contains(l)).cloned().collect();
        }
        let into = &mut self.layers;
        into.all.extend(all);
        into.lists.entry("OFF").or_default().extend(hidden);
        for key in ["Order", "RBGroups", "Locked", "AS"] {
            into.lists.entry(key).or_default().extend(list(doc, &d, key.as_bytes()));
        }
    }

    fn finish(mut self, root: ObjectId, stop: Stop) -> Result<Vec<u8>> {
        let count: usize = self.pages.iter().map(|p| p.1).sum();
        let kids: Vec<Object> = self.pages.iter().map(|p| Object::Reference(p.0)).collect();
        self.objects.insert(root, dict([("Type", name("Pages")), ("Kids", kids.into()), ("Count", (count as i64).into())]).into());
        let mut catalog = dict([("Type", name("Catalog")), ("Pages", Object::Reference(root)), ("PageMode", name("UseOutlines"))]);
        let outlines = self.outlines();
        catalog.set("Outlines", outlines);

        if self.labels.iter().any(Option::is_some) {
            let (mut nums, mut start) = (Vec::new(), 0);
            for (own, (_, n)) in std::mem::take(&mut self.labels).into_iter().zip(&self.pages) {
                let own = own.unwrap_or_else(|| vec![(0, dict([("S", name("D")), ("St", (start + 1).into())]).into())]);
                if own[0].0 != 0 {
                    nums.extend([start.into(), dict([("S", name("D"))]).into()]);
                }
                for (at, label) in own {
                    if (0..*n as i64).contains(&at) {
                        nums.extend([(start + at).into(), label]);
                    }
                }
                start += *n as i64;
            }
            catalog.set("PageLabels", dict([("Nums", Object::Array(nums))]));
        }
        if !self.fields.is_empty() {
            let mut form = std::mem::take(&mut self.form);
            form.set("Fields", std::mem::take(&mut self.fields));
            catalog.set("AcroForm", form);
        }
        if !self.layers.all.is_empty() {
            let layers = std::mem::take(&mut self.layers);
            let mut d = dict([("Name", text("Default"))]);
            for (k, v) in layers.lists {
                if !v.is_empty() {
                    d.set(k, v);
                }
            }
            catalog.set("OCProperties", dict([("OCGs", layers.all.into()), ("D", d.into())]));
        }
        if !self.attached.is_empty() {
            let mut files = std::mem::take(&mut self.attached);
            let mut used = HashSet::new();
            for (k, _) in &mut files {
                while !used.insert(k.clone()) {
                    k.push(b'_');
                }
            }
            files.sort_by(|a, b| a.0.cmp(&b.0));
            let names: Vec<Object> = files.into_iter().flat_map(|(k, v)| [Object::String(k, StringFormat::Hexadecimal), v]).collect();
            catalog.set("Names", dict([("EmbeddedFiles", dict([("Names", names.into())]).into())]));
        }
        if !self.structure.is_empty() {
            let every = self.structure.len() == self.pages.len();
            let top = self.id();
            for s in &self.structure {
                if let Object::Reference(id) = s
                    && let Some(Object::Dictionary(d)) = self.objects.get_mut(id)
                {
                    d.set("P", Object::Reference(top));
                }
            }
            self.parents.sort_by_key(|p| p.0);
            let nums: Vec<Object> = std::mem::take(&mut self.parents).into_iter().flat_map(|(k, v)| [k.into(), v]).collect();
            let parents = self.put(dict([("Nums", nums.into())]));
            let mut d = dict([
                ("Type", name("StructTreeRoot")),
                ("K", std::mem::take(&mut self.structure).into()),
                ("ParentTree", parents),
                ("ParentTreeNextKey", self.next_parent.into()),
            ]);
            for (k, v) in [("RoleMap", std::mem::take(&mut self.roles)), ("ClassMap", std::mem::take(&mut self.classes))] {
                if !v.is_empty() {
                    d.set(k, v);
                }
            }
            self.objects.insert(top, d.into());
            catalog.set("StructTreeRoot", Object::Reference(top));
            if every {
                catalog.set("MarkInfo", dict([("Marked", true.into())]));
            }
        }
        // What holds for all of them holds for the whole.
        if let Some(Some(first)) = self.languages.first()
            && self.languages.iter().all(|l| l.as_ref() == Some(first))
        {
            catalog.set("Lang", first.clone());
        }

        let mut doc = Document::with_version(self.version.clone());
        let catalog = self.put(catalog);
        let info = self.put(dict([("Producer", text("Muunna"))]));
        doc.objects = self.objects;
        doc.max_id = self.next - 1;
        doc.trailer.set("Root", catalog);
        doc.trailer.set("Info", info);
        crate::compress::pdf::pack(doc, stop)
    }

    /// One bookmark for each document, with its own inside.
    fn outlines(&mut self) -> Object {
        let top = self.id();
        let parts = std::mem::take(&mut self.bookmarks);
        let ids: Vec<ObjectId> = parts.iter().map(|_| self.id()).collect();
        for (i, b) in parts.into_iter().enumerate() {
            let mut d = dict([
                ("Title", text(&b.title)),
                ("Parent", Object::Reference(top)),
                ("Dest", vec![Object::Reference(b.page), name("Fit")].into()),
            ]);
            if i > 0 {
                d.set("Prev", Object::Reference(ids[i - 1]));
            }
            if let Some(next) = ids.get(i + 1) {
                d.set("Next", Object::Reference(*next));
            }
            if let Some((first, last, count)) = b.inside {
                // Closed: a negative count.
                d.set("First", Object::Reference(first));
                d.set("Last", Object::Reference(last));
                d.set("Count", -count);
                let (mut at, mut seen) = (Some(first), HashSet::new());
                while let Some(id) = at.filter(|id| seen.insert(*id)) {
                    let Some(Object::Dictionary(o)) = self.objects.get_mut(&id) else { break };
                    o.set("Parent", Object::Reference(ids[i]));
                    at = o.get(b"Next").and_then(Object::as_reference).ok();
                }
            }
            self.objects.insert(ids[i], d.into());
        }
        let d = dict([
            ("Type", name("Outlines")),
            ("First", Object::Reference(ids[0])),
            ("Last", Object::Reference(ids[ids.len() - 1])),
            ("Count", (ids.len() as i64).into()),
        ]);
        self.objects.insert(top, d.into());
        Object::Reference(top)
    }
}

/// Two documents may give the same name to two places: links go straight to the place instead.
fn name_links(doc: &mut Document, catalog: &Dictionary) {
    let mut places: HashMap<Vec<u8>, Object> = HashMap::new();
    let place = |doc: &Document, o: &Object| -> Option<Object> {
        match doc.dereference(o).ok()?.1 {
            Object::Array(a) => Some(Object::Array(a.clone())),
            Object::Dictionary(d) => d.get_deref(b"D", doc).ok()?.as_array().ok().cloned().map(Object::Array),
            _ => None,
        }
    };
    for (k, v) in inner(doc, catalog, b"Dests").unwrap_or_default().iter() {
        if let Some(p) = place(doc, v) {
            places.insert(k.clone(), p);
        }
    }
    if let Some(names) = inner(doc, catalog, b"Names") {
        for (k, v) in tree(doc, &names, b"Dests", b"Names") {
            if let (Object::String(k, _), Some(p)) = (k, place(doc, &v)) {
                places.insert(k, p);
            }
        }
    }
    if places.is_empty() {
        return;
    }
    let point = |d: &mut Dictionary, key: &str| {
        let found = match d.get(key.as_bytes()) {
            Ok(Object::String(s, _) | Object::Name(s)) => places.get(s).cloned(),
            _ => None,
        };
        if let Some(p) = found {
            d.set(key, p);
        }
    };
    for o in doc.objects.values_mut() {
        each_dict(o, &mut |d| {
            point(d, "Dest");
            if is_name(d, b"S", b"GoTo") {
                point(d, "D");
            }
        });
    }
}

/// A signature covers one exact file: in another it could only be reported as broken.
fn unsign(doc: &mut Document) {
    for o in doc.objects.values_mut() {
        if let Object::Dictionary(d) = o
            && is_name(d, b"FT", b"Sig")
        {
            d.remove(b"V");
        }
    }
}
