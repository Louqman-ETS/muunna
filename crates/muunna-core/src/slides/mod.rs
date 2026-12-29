//! PowerPoint to PDF, slide for slide.
//!
//! Each visible slide becomes a page of its size, with its background, its text boxes, its shapes and its
//! pictures where they stand, dressed by the layout, the master and the theme. The lines of text and the
//! drawing are those of Word to PDF.
//!
//! Not there yet: the look of tables, charts, diagrams and effects.

mod lines;
mod place;
mod read;
mod shapes;
mod text;
mod theme;
mod tint;

use crate::Result;

pub fn to_pdf(data: Vec<u8>) -> Result<Vec<u8>> {
    let work = move || {
        let (doc, sheets) = read::read(data)?;
        let (pages, fonts) = place::run(&doc, &sheets);
        crate::word::draw::pdf(&doc, pages, &fonts)
    };
    // A file that breaks the engine takes the common path instead.
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(work)).unwrap_or_else(|_| Err(crate::invalid("unusual PowerPoint file")))
}

#[cfg(test)]
mod tests {
    use super::place::What;
    use crate::doc::xml::{Package, PackageWriter};
    use crate::word::model::{Item, Kind};
    use std::sync::Mutex;

    const DECK: &[u8] = include_bytes!("../../../../samples/slides.pptx");

    fn draw(pdf: Vec<u8>) -> Vec<image::RgbImage> {
        let pdf = crate::pdf::open(pdf).unwrap();
        let out = Mutex::new(vec![image::RgbImage::new(1, 1); pdf.pages().len()]);
        // One pixel for a point.
        crate::pdf::render_pages(&pdf, 72.0, &|| false, |i, img| {
            out.lock().unwrap()[i] = image::DynamicImage::from(img).to_rgb8();
            Ok(())
        })
        .unwrap();
        out.into_inner().unwrap()
    }

    fn parts() -> Vec<(String, Vec<u8>)> {
        let mut whole = Package::open(DECK.to_vec()).unwrap();
        let names: Vec<String> = zip::ZipArchive::new(std::io::Cursor::new(DECK)).unwrap().file_names().filter_map(|n| Some(n.ok()?.into_owned())).collect();
        names.into_iter().filter_map(|n| Some((n.clone(), whole.bytes(&n)?))).collect()
    }

    fn pack<'a>(parts: impl Iterator<Item = (&'a str, Vec<u8>)>) -> Vec<u8> {
        let mut out = PackageWriter::new();
        for (n, d) in parts {
            out.add(n, &d).unwrap();
        }
        out.finish().unwrap()
    }

    /// The sample with some words of its parts changed, and new pictures of one line, named by their width.
    fn altered(changes: &[(&str, &str, &str)], pictures: &[u32]) -> Vec<u8> {
        let mut parts = parts();
        for (part, from, to) in changes {
            let (_, d) = parts.iter_mut().find(|p| p.0.ends_with(part)).unwrap();
            let text = String::from_utf8(d.clone()).unwrap();
            assert!(text.contains(from), "{from} in {part}");
            *d = text.replacen(from, to, 1).into_bytes();
        }
        for w in pictures {
            let mut png = std::io::Cursor::new(Vec::new());
            image::RgbImage::new(*w, 1).write_to(&mut png, image::ImageFormat::Png).unwrap();
            parts.push((format!("ppt/media/{w}.png"), png.into_inner()));
        }
        pack(parts.iter().map(|(n, d)| (n.as_str(), d.clone())))
    }

    #[test]
    fn slides_keep_their_look() {
        let pdf = super::to_pdf(DECK.to_vec()).unwrap();
        let text = crate::doc::plain_blocks(&crate::pdf::read(pdf.clone(), &|| false).unwrap().blocks);
        let pages = draw(pdf);
        assert_eq!(pages.len(), 6, "a hidden slide makes no page");
        assert!(text.contains("A week by the lake") && !text.contains("Not for the guests"));
        assert!(pages.iter().all(|p| p.dimensions() == (960, 540)), "pages have the size of the slides");
        let near = |page: usize, x: u32, y: u32, want: [u8; 3], what: &str| {
            let got = pages[page].get_pixel(x, y).0;
            assert!((0..3).all(|i| got[i].abs_diff(want[i]) < 12), "{what}: {got:?} in place of {want:?}");
        };
        let (dark, light, green, yellow) = ([20, 33, 61], [244, 241, 234], [42, 157, 143], [250, 235, 55]);
        near(0, 5, 500, dark, "the background of the layout");
        near(0, 100, 333, [233, 160, 59], "the line drawn by the layout");
        near(1, 500, 480, light, "the background of the master");
        near(1, 5, 500, green, "the band of the master");
        near(1, 750, 280, yellow, "a cropped picture");
        near(1, 590, 280, light, "nothing beside it");
        near(3, 345, 205, yellow, "a round picture");
        near(3, 275, 135, light, "cut in its corners");
        near(4, 200, 160, green, "the fill of a shape");
        near(5, 250, 165, dark, "an arrow between two shapes");
        near(5, 365, 175, [209, 73, 91], "a round shape");
        near(5, 303, 130, light, "cut in its corners");
        assert!(pages[2].get_pixel(500, 5).0[0] < 200 && pages[2].get_pixel(500, 535).0[0] > 240, "a gradient from top to bottom");
        let white = pages[0].enumerate_pixels().filter(|(_, y, p)| (190..330).contains(y) && p.0 == [255; 3]).count();
        assert!(white > 1000, "a white title, large, over its line: {white}");
    }

    #[test]
    fn damaged_files_are_read_as_far_as_possible() {
        let parts = parts();
        let with = |change: &dyn Fn(&str, &[u8]) -> Option<Vec<u8>>| pack(parts.iter().filter_map(|(n, d)| Some((n.as_str(), change(n, d)?))));
        let work = |data: Vec<u8>| super::read::read(data).map(|(doc, sheets)| super::place::run(&doc, &sheets).0.len());
        for gone in ["theme/theme1.xml", "slideMasters/slideMaster1.xml", "slideLayouts/slideLayout2.xml", "media/image1.png", "slides/_rels/slide2.xml.rels"] {
            assert!(parts.iter().any(|p| p.0.ends_with(gone)), "{gone}");
            let n = work(with(&|n, d| (!n.ends_with(gone)).then(|| d.to_vec()))).unwrap();
            assert_eq!(n, 6, "without {gone}");
            let cut = work(with(&|n, d| Some(if n.ends_with(gone) { d[..d.len() / 2].to_vec() } else { d.to_vec() }))).unwrap();
            assert_eq!(cut, 6, "half of {gone}");
        }
        for (from, to) in [("<a:off x=\"", "<a:off x=\"NaN"), ("sz=\"", "sz=\"-99999999999"), ("cx=\"", "cx=\"9999999999999"), ("idx=\"", "idx=\"77777777777777777777"), ("val=\"", "val=\"é")] {
            let odd = with(&|n, d| Some(if n.ends_with(".xml") { String::from_utf8_lossy(d).replace(from, to).into_bytes() } else { d.to_vec() }));
            let _ = work(odd);
        }
        assert!(super::to_pdf(b"not a presentation".to_vec()).is_err());
    }

    #[test]
    fn a_paragraph_dresses_its_runs() {
        let own = r#"<a:p><a:pPr><a:defRPr sz="4000" b="1"><a:solidFill><a:srgbClr val="FF0000"/></a:solidFill></a:defRPr></a:pPr><a:r><a:t>all</a:t></a:r><a:r><a:rPr sz="1200"><a:solidFill><a:srgbClr val="00FF00"/></a:solidFill></a:rPr><a:t>some</a:t></a:r></a:p><a:p><a:r><a:t>none"#;
        let (_, sheets) = super::read::read(altered(&[("slides/slide1.xml", "<a:p><a:r><a:t>What we saw, and what we ate", own)], &[])).unwrap();
        let text = sheets[0].parts.iter().filter_map(|p| p.text.as_ref()).last().unwrap();
        let runs: Vec<_> = text.items.iter().flat_map(|i| if let Item::Para(p) = i { p.runs.as_slice() } else { &[] }).collect();
        let look = |i: usize, want: &str| {
            assert!(matches!(&runs[i].kind, Kind::Text(t) if t == want));
            (runs[i].fmt.size, runs[i].fmt.bold, runs[i].fmt.color)
        };
        assert_eq!(look(0, "all"), (40.0, true, Some([255, 0, 0])), "the paragraph speaks for a run without words of its own");
        assert_eq!(look(1, "some"), (12.0, true, Some([0, 255, 0])), "a run has the last word");
        assert_ne!(look(2, "none").2, Some([255, 0, 0]), "the next paragraph keeps the look of its place");
    }

    #[test]
    fn a_picture_is_named_by_the_part_that_states_it() {
        let link = |w: u32| format!(r#"<Relationship Id="rId77" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/image" Target="../media/{w}.png"/></Relationships>"#);
        let fill = r#"<a:blipFill><a:blip r:embed="rId77"/><a:stretch><a:fillRect/></a:stretch></a:blipFill>"#;
        let back = format!("<p:bgPr>{fill}<a:effectLst/></p:bgPr>");
        let see = r#"<p:sp useBgFill="1"><p:nvSpPr><p:cNvPr id="9" name=""/><p:cNvSpPr/><p:nvPr/></p:nvSpPr><p:spPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="12700" cy="12700"/></a:xfrm></p:spPr></p:sp></p:spTree>"#;
        let (layout, slide) = (link(7), link(5));
        let title = r#"<a:ext cx="8890000" cy="1651000"/></a:xfrm>"#;
        let shape = format!("{title}{fill}");
        let plain = r#"<p:bgPr><a:solidFill><a:schemeClr val="tx2"/></a:solidFill><a:effectLst/></p:bgPr>"#;
        let of_layout = [("slideLayouts/_rels/slideLayout1.xml.rels", "</Relationships>", layout.as_str()), ("slides/slide1.xml", "</p:spTree>", see)];
        let same_name = ("slides/_rels/slide1.xml.rels", "</Relationships>", slide.as_str());
        for collide in [false, true] {
            for (from, to, seen) in [(title, &shape, 1), (plain, &back, 2)] {
                let mut changes = of_layout.to_vec();
                changes.push(("slideLayouts/slideLayout1.xml", from, to));
                changes.extend(collide.then_some(same_name));
                let (doc, sheets) = super::read::read(altered(&changes, &[5, 7])).unwrap();
                let width = |w: &What| if let What::Picture { id, .. } = w { Some(doc.images[*id].width) } else { None };
                let widths: Vec<u32> = sheets[0].parts.iter().filter_map(|p| if let What::Through { back, .. } = &p.what { width(back) } else { width(&p.what) }).collect();
                assert_eq!(widths, vec![7; seen], "the slide has a picture of the same name: {collide}");
            }
        }
    }

    #[test]
    fn text_fades_and_turns_in_its_box() {
        let boxed = |x: u32, y: u32, body: &str, look: &str| {
            let (x, y) = (x * 12700, y * 12700);
            format!(
                r#"<p:sp><p:nvSpPr><p:cNvPr id="9" name=""/><p:cNvSpPr txBox="1"/><p:nvPr/></p:nvSpPr><p:spPr><a:xfrm><a:off x="{x}" y="{y}"/><a:ext cx="1524000" cy="1524000"/></a:xfrm></p:spPr><p:txBody><a:bodyPr anchor="ctr"{body}/><a:p><a:pPr algn="ctr"/><a:r><a:rPr sz="2400" b="1">{look}</a:rPr><a:t>HHHH</a:t></a:r></a:p></p:txBody></p:sp>"#
            )
        };
        let red = |a: u32| format!(r#"<a:solidFill><a:srgbClr val="FF0000"><a:alpha val="{a}"/></a:srgbClr></a:solidFill>"#);
        let looks = ["<a:noFill/>".to_string(), red(0), red(50_000), red(100_000), format!("<a:ln><a:noFill/></a:ln>{}", red(0))];
        let mut shapes: String = looks.iter().enumerate().map(|(i, l)| boxed(20 + 180 * i as u32, 420, "", l)).collect();
        for (i, body) in ["", r#" rot="5400000""#, r#" rot="5400000" vert="vert""#].iter().enumerate() {
            shapes += &boxed(20 + 180 * i as u32, 20, body, &red(100_000));
        }
        let page = draw(super::to_pdf(altered(&[("slides/slide1.xml", "</p:spTree>", &format!("{shapes}</p:spTree>"))], &[])).unwrap()).swap_remove(0);
        // The strongest red of a box, then how wide and how high its ink is.
        let ink = |x: u32, y: u32| {
            let list: Vec<_> = page.enumerate_pixels().filter(|(a, b, p)| (x..x + 120).contains(a) && (y..y + 120).contains(b) && p.0[0] > 60).map(|(a, b, p)| (p.0[0], a, b)).collect();
            let long = |k: fn(&(u8, u32, u32)) -> u32| list.iter().map(k).max().unwrap_or(0) - list.iter().map(k).min().unwrap_or(0);
            (list.iter().map(|p| p.0).max().unwrap_or(0), long(|p| p.1), long(|p| p.2))
        };
        let seen: Vec<u8> = (0..5).map(|i| ink(20 + 180 * i, 420).0).collect();
        assert_eq!([seen[0], seen[1], seen[4]], [0; 3], "text without a fill, or with a clear one, does not show");
        assert!((120..150).contains(&seen[2]), "half of the red over the dark background: {}", seen[2]);
        assert!(seen[3] > 240, "opaque text: {seen:?}");
        let (flat, side, over) = (ink(20, 20), ink(200, 20), ink(380, 20));
        assert!(flat.1 > 2 * flat.2, "text along its box: {flat:?}");
        assert!(side.2 > 2 * side.1 && side.2.abs_diff(flat.1) < 3, "turned by a quarter: {side:?}");
        assert!(over.1 > 2 * over.2, "turned once more by its direction: {over:?}");
    }

    #[test]
    fn clear_letters_show_by_their_outline() {
        let clear = r#"<a:solidFill><a:srgbClr val="FF0000"><a:alpha val="0"/></a:srgbClr></a:solidFill>"#;
        let edge = r#"<a:ln w="25400"><a:solidFill><a:srgbClr val="0000FF"/></a:solidFill></a:ln>"#;
        let red = r#"<a:solidFill><a:srgbClr val="FF0000"/></a:solidFill>"#;
        // What the paragraph says, what the run says, and what shows.
        let cases = [
            ("", format!("{edge}<a:noFill/>"), Some([0, 0, 255])),
            ("", format!("{edge}{clear}"), Some([0, 0, 255])),
            (edge, clear.to_string(), Some([0, 0, 255])),
            (clear, edge.to_string(), Some([0, 0, 255])),
            (edge, format!("<a:ln><a:noFill/></a:ln>{clear}"), None),
            ("", clear.to_string(), None),
            ("", format!("{edge}{red}"), Some([255, 0, 0])),
        ];
        let runs: String = cases.iter().map(|(p, r, _)| format!("<a:p><a:pPr><a:defRPr>{p}</a:defRPr></a:pPr><a:r><a:rPr>{r}</a:rPr><a:t>x</a:t></a:r></a:p>")).collect();
        let (_, sheets) = super::read::read(altered(&[("slides/slide1.xml", "<a:p><a:r><a:t>What we saw, and what we ate</a:t></a:r></a:p>", &runs)], &[])).unwrap();
        let text = sheets[0].parts.iter().filter_map(|p| p.text.as_ref()).last().unwrap();
        for (item, (p, r, want)) in text.items.iter().zip(&cases) {
            let Item::Para(para) = item else { panic!() };
            let f = &para.runs[0].fmt;
            assert_eq!(f.color.filter(|_| f.opacity > 0.0), *want, "{p} then {r}");
        }
    }

    #[test]
    fn lines_have_their_dashes_and_their_heads() {
        let line = |y: u32, flip: &str, inner: &str| {
            let y = y * 12700;
            format!(
                r#"<p:cxnSp><p:nvCxnSpPr><p:cNvPr id="9" name=""/><p:cNvCxnSpPr/><p:nvPr/></p:nvCxnSpPr><p:spPr><a:xfrm{flip}><a:off x="1270000" y="{y}"/><a:ext cx="2540000" cy="0"/></a:xfrm><a:prstGeom prst="line"/><a:ln w="50800"><a:solidFill><a:srgbClr val="FF0000"/></a:solidFill>{inner}</a:ln></p:spPr></p:cxnSp>"#
            )
        };
        let head = r#"<a:tailEnd type="triangle"/>"#;
        let boxed = r#"<p:sp><p:nvSpPr><p:cNvPr id="9" name=""/><p:cNvSpPr/><p:nvPr/></p:nvSpPr><p:spPr><a:xfrm><a:off x="6350000" y="254000"/><a:ext cx="1270000" cy="1270000"/></a:xfrm><a:prstGeom prst="rect"/><a:ln w="50800"><a:solidFill><a:srgbClr val="FF0000"/></a:solidFill></a:ln></p:spPr></p:sp>"#;
        let shapes = [line(30, "", ""), line(60, "", r#"<a:prstDash val="dash"/>"#), line(90, "", head), line(120, r#" flipH="1""#, head), boxed.to_string()].concat();
        let page = draw(super::to_pdf(altered(&[("slides/slide1.xml", "</p:spTree>", &format!("{shapes}</p:spTree>"))], &[])).unwrap()).swap_remove(0);
        let red = |x: u32, y: u32| page.get_pixel(x, y).0[0] > 200;
        let row = |y: u32| (100..300).filter(|x| red(*x, y)).count();
        let high = |x: u32, y: u32| (y - 12..y + 12).filter(|y| red(x, *y)).count();
        assert!(row(30) >= 199 && !red(98, 30) && !red(301, 30), "a whole line");
        // Dashes of four widths and gaps of three.
        assert!((105..125).contains(&row(60)) && red(110, 60) && !red(122, 60), "dashes: {}", row(60));
        assert!((7..13).contains(&high(290, 90)) && high(120, 90) <= 5 && !red(301, 90), "a head at the end: {} and {}", high(290, 90), high(120, 90));
        assert!(high(110, 120) > 6 && high(280, 120) <= 5, "at the other end of a mirrored line");
        assert!(red(500, 60) && red(550, 20) && !red(550, 70), "an outline without a fill");
    }

    #[test]
    fn the_background_stays_behind_a_turned_shape() {
        let across = r#"<p:bgPr><a:gradFill><a:gsLst><a:gs pos="0"><a:srgbClr val="00FF00"/></a:gs><a:gs pos="100000"><a:srgbClr val="FF0000"/></a:gs></a:gsLst><a:lin ang="0"/></a:gradFill><a:effectLst/></p:bgPr>"#;
        let plain = r#"<p:bgPr><a:solidFill><a:schemeClr val="tx2"/></a:solidFill><a:effectLst/></p:bgPr>"#;
        let shape = |x: u32, y: u32, size: u32, more: &str, turn: u32, fill: &str| {
            let (x, y, size, turn) = (x * 12700, y * 12700, size * 12700, turn * 60000);
            format!(r#"<p:sp{more}><p:nvSpPr><p:cNvPr id="9" name=""/><p:cNvSpPr/><p:nvPr/></p:nvSpPr><p:spPr><a:xfrm rot="{turn}"><a:off x="{x}" y="{y}"/><a:ext cx="{size}" cy="{size}"/></a:xfrm><a:prstGeom prst="rect"/>{fill}</p:spPr></p:sp>"#)
        };
        let white = r#"<a:solidFill><a:srgbClr val="FFFFFF"/></a:solidFill>"#;
        let mut shapes = String::new();
        for (i, turn) in [0, 90, 180, 45].into_iter().enumerate() {
            let x = 30 + 220 * i as u32;
            shapes += &shape(x, 10, 160, "", 0, white);
            shapes += &shape(x + 40, 50, 80, r#" useBgFill="1""#, turn, "");
        }
        let page = draw(super::to_pdf(altered(&[("slideLayouts/slideLayout1.xml", plain, across), ("slides/slide1.xml", "</p:spTree>", &format!("{shapes}</p:spTree>"))], &[])).unwrap()).swap_remove(0);
        for i in 0..4 {
            let x = 30 + 220 * i;
            assert_eq!(page.get_pixel(x + 10, 20).0, [255; 3]);
            for (dx, dy) in [(80, 90), (65, 90), (95, 90), (80, 70), (80, 110)] {
                let (got, want) = (page.get_pixel(x + dx, dy).0, page.get_pixel(x + dx, 5).0);
                assert!((0..3).all(|c| got[c].abs_diff(want[c]) < 6), "shape {i}: {got:?} in place of {want:?}");
            }
        }
    }
}
