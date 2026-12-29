//! PowerPoint to PDF, slide for slide.
//!
//! Each visible slide becomes a page of its size, with its background, its text boxes and its pictures
//! where they stand, dressed by the layout, the master and the theme. The lines of text and the
//! drawing are those of Word to PDF.
//!
//! Not there yet: lines, arrows and the outline of shapes, the look of tables, charts and diagrams.

mod place;
mod read;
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
    use crate::doc::xml::{Package, PackageWriter};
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

    #[test]
    fn slides_keep_their_look() {
        let pdf = super::to_pdf(DECK.to_vec()).unwrap();
        let text = crate::doc::plain_blocks(&crate::pdf::read(pdf.clone(), &|| false).unwrap().blocks);
        let pages = draw(pdf);
        assert_eq!(pages.len(), 5, "a hidden slide makes no page");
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
        assert!(pages[2].get_pixel(500, 5).0[0] < 200 && pages[2].get_pixel(500, 535).0[0] > 240, "a gradient from top to bottom");
        let white = pages[0].enumerate_pixels().filter(|(_, y, p)| (190..330).contains(y) && p.0 == [255; 3]).count();
        assert!(white > 1000, "a white title, large, over its line: {white}");
    }

    #[test]
    fn damaged_files_are_read_as_far_as_possible() {
        let mut whole = Package::open(DECK.to_vec()).unwrap();
        let names: Vec<String> = zip::ZipArchive::new(std::io::Cursor::new(DECK)).unwrap().file_names().filter_map(|n| Some(n.ok()?.into_owned())).collect();
        let parts: Vec<(String, Vec<u8>)> = names.into_iter().filter_map(|n| Some((n.clone(), whole.bytes(&n)?))).collect();
        let with = |change: &dyn Fn(&str, &[u8]) -> Option<Vec<u8>>| {
            let mut out = PackageWriter::new();
            for (n, d) in &parts {
                if let Some(d) = change(n, d) {
                    out.add(n, &d).unwrap();
                }
            }
            out.finish().unwrap()
        };
        let work = |data: Vec<u8>| super::read::read(data).map(|(doc, sheets)| super::place::run(&doc, &sheets).0.len());
        for gone in ["theme/theme1.xml", "slideMasters/slideMaster1.xml", "slideLayouts/slideLayout2.xml", "media/image1.png", "slides/_rels/slide2.xml.rels"] {
            assert!(parts.iter().any(|p| p.0.ends_with(gone)), "{gone}");
            let n = work(with(&|n, d| (!n.ends_with(gone)).then(|| d.to_vec()))).unwrap();
            assert_eq!(n, 5, "without {gone}");
            let cut = work(with(&|n, d| Some(if n.ends_with(gone) { d[..d.len() / 2].to_vec() } else { d.to_vec() }))).unwrap();
            assert_eq!(cut, 5, "half of {gone}");
        }
        for (from, to) in [("<a:off x=\"", "<a:off x=\"NaN"), ("sz=\"", "sz=\"-99999999999"), ("cx=\"", "cx=\"9999999999999"), ("idx=\"", "idx=\"77777777777777777777"), ("val=\"", "val=\"é")] {
            let odd = with(&|n, d| Some(if n.ends_with(".xml") { String::from_utf8_lossy(d).replace(from, to).into_bytes() } else { d.to_vec() }));
            let _ = work(odd);
        }
        assert!(super::to_pdf(b"not a presentation".to_vec()).is_err());
    }
}
