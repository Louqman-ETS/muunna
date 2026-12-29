//! Runs real conversions on files made on the spot, then reads the results back.

use muunna_core::{Error, Format, Job, Kind, Lost, Options, convert, default_output, merge, targets};
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;

struct Dir(PathBuf);

impl Dir {
    fn new(name: &str) -> Dir {
        let d = std::env::temp_dir().join(format!("muunna-it-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        Dir(d)
    }
    fn put(&self, name: &str, data: impl AsRef<[u8]>) -> PathBuf {
        let p = self.0.join(name);
        std::fs::write(&p, data).unwrap();
        p
    }
    fn run(&self, input: &Path, to: Format) -> Result<PathBuf, Error> {
        let output = default_output(input, to, Some(&self.0.join("out")));
        let job = Job { input: input.into(), output, to, options: Options::default() };
        convert(&job, &AtomicBool::new(false)).map(|o| o.files[0].clone())
    }
    fn lost(&self, input: &Path, to: Format) -> Lost {
        let output = default_output(input, to, Some(&self.0.join("out")));
        let job = Job { input: input.into(), output, to, options: Options::default() };
        convert(&job, &AtomicBool::new(false)).unwrap_or_else(|e| panic!("{} -> {to:?}: {e}", input.display())).lost
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

const GUIDE: &str = "# Guide d'été

Un paragraphe avec du **gras**, de l'*italique* et un [lien](https://example.org/a?b=1&c=2).

## Listes

- Premier
- Deuxième
  - Dedans

1. Un
2. Deux

| Produit | Prix |
| --- | ---: |
| Clavier | 49,90 |
| Écran | 289 |

```
let x = \"a < b && c\";
```

> Une citation.

Pièges : #panic(\"non\") \\$x\\$ @ref <b>gras</b> & fin.
";

#[test]
fn every_document_pair_keeps_the_text() {
    let d = Dir::new("docs");
    let md = d.put("guide.md", GUIDE);
    let readable = [Format::Pdf, Format::Docx, Format::Odt, Format::Html, Format::Epub, Format::Rtf, Format::Text];
    for mid in readable {
        let a = d.run(&md, mid).unwrap_or_else(|e| panic!("md -> {mid:?}: {e}"));
        assert_eq!(Format::detect(&a), Some(mid));
        for (to, _) in targets(mid).into_iter().filter(|t| t.0.kind() == Kind::Document) {
            let b = d.run(&a, to).unwrap_or_else(|e| panic!("{mid:?} -> {to:?}: {e}"));
            let back = if to == Format::Text { b } else { d.run(&b, Format::Text).unwrap_or_else(|e| panic!("{to:?} -> txt: {e}")) };
            let text = std::fs::read_to_string(back).unwrap().split_whitespace().collect::<Vec<_>>().join(" ");
            for word in ["Guide d'été", "du gras, de l'italique", "Deuxième", "Dedans", "Clavier", "289", "a < b && c", "Une citation.", "#panic(\"non\")", "& fin."] {
                assert!(text.contains(word), "{mid:?} -> {to:?} lost {word:?}: {text}");
            }
        }
    }
}

#[test]
fn markdown_keeps_literal_asterisks_in_code() {
    let d = Dir::new("stars");
    let html = d.put("a.html", "<p><b>A<u>B</u></b> <code>12****34</code></p>");
    let md = std::fs::read_to_string(d.run(&html, Format::Markdown).unwrap()).unwrap();
    assert!(md.contains("**AB** `12****34`"), "{md}");
}

#[test]
fn structure_survives_word_and_opendocument() {
    let d = Dir::new("structure");
    let md = d.put("guide.md", GUIDE);
    for mid in [Format::Docx, Format::Odt, Format::Html, Format::Epub, Format::Pdf] {
        let a = d.run(&md, mid).unwrap();
        let back = std::fs::read_to_string(d.run(&a, Format::Markdown).unwrap()).unwrap();
        for part in ["# Guide d'été", "**gras**", "*italique*", "[lien](https://example.org/a?b=1&c=2)", "## Listes", "- Deuxième\n  - Dedans", "1. Un\n2. Deux", "| Clavier | 49,90 |"] {
            assert!(back.contains(part), "{mid:?} lost {part:?} in\n{back}");
        }
    }
}

#[test]
fn markdown_preserves_a_trailing_backslash() {
    let d = Dir::new("path");
    let txt = d.put("path.txt", r"C:\temp\");
    let md = d.run(&txt, Format::Markdown).unwrap();
    let back = std::fs::read_to_string(d.run(&md, Format::Text).unwrap()).unwrap();
    assert!(back.trim_end().ends_with(r"C:\temp\"), "{back}");
    let html = d.put("end.html", "<p>A<br>&nbsp;</p>");
    let md = std::fs::read_to_string(d.run(&html, Format::Markdown).unwrap()).unwrap();
    assert!(md.trim_end().ends_with('A'), "{md}");
}

#[test]
fn every_picture_pair_keeps_the_size() {
    let d = Dir::new("pictures");
    let img = image::RgbImage::from_fn(97, 61, |x, y| image::Rgb([(x * 2) as u8, (y * 4) as u8, 90]));
    let png = d.0.join("a.png");
    img.save(&png).unwrap();
    for (mid, _) in targets(Format::Png).into_iter().filter(|t| t.0.kind() == Kind::Image) {
        let a = d.run(&png, mid).unwrap_or_else(|e| panic!("png -> {mid:?}: {e}"));
        // Reading AVIF is left to the system.
        if mid == Format::Avif {
            continue;
        }
        for (to, _) in targets(mid) {
            let b = d.run(&a, to).unwrap_or_else(|e| panic!("{mid:?} -> {to:?}: {e}"));
            if to.kind() == Kind::Image && to != Format::Avif {
                let back = image::ImageReader::open(&b).unwrap().with_guessed_format().unwrap();
                let back = if to == Format::Tga { image::ImageReader::open(&b).unwrap() } else { back };
                assert_eq!(back.into_dimensions().unwrap(), (97, 61), "{mid:?} -> {to:?}");
            }
        }
    }
}

#[test]
fn transparency_becomes_white_in_jpeg() {
    let d = Dir::new("alpha");
    let p = d.0.join("a.png");
    image::RgbaImage::from_pixel(20, 20, image::Rgba([0, 0, 0, 0])).save(&p).unwrap();
    let j = image::open(d.run(&p, Format::Jpeg).unwrap()).unwrap().to_rgb8();
    assert!(j.get_pixel(10, 10).0.iter().all(|v| *v > 250));
}

#[test]
fn json_keeps_columns_with_missing_or_colliding_names() {
    let d = Dir::new("headers");
    let csv = d.put("a.csv", "a,a_3,a\n1,2,3,4\n");
    let json = std::fs::read(d.run(&csv, Format::Json).unwrap()).unwrap();
    let rows: serde_json::Value = serde_json::from_slice(&json).unwrap();
    assert_eq!(rows, serde_json::json!([{"a": 1, "a_3": 2, "a_4": 3, "_4": 4}]));
}

#[test]
fn spreadsheets_keep_their_values() {
    let d = Dir::new("sheets");
    let csv = d.put("a.csv", "Nom,Montant,Code,Date\nÉlodie,1234.5,007,2026-01-31\n\"Dupont, Jean\",-3,12,\n");
    for mid in [Format::Xlsx, Format::Ods, Format::Tsv, Format::Json, Format::Yaml] {
        let a = d.run(&csv, mid).unwrap();
        let b = d.run(&a, Format::Csv).unwrap();
        let text = std::fs::read_to_string(b).unwrap();
        assert!(text.starts_with('\u{feff}'), "{mid:?}");
        let lines: Vec<&str> = text.trim_start_matches('\u{feff}').lines().collect();
        assert_eq!(lines[1], "Élodie,1234.5,007,2026-01-31", "{mid:?}");
        assert!(lines[2].starts_with("\"Dupont, Jean\",-3,12"), "{mid:?}: {}", lines[2]);
    }
    // Semicolons and decimal commas, as French spreadsheets write them.
    let fr = d.put("fr.csv", "Nom;Prix\nThé;4,5\nCafé;3\n");
    let json = std::fs::read_to_string(d.run(&fr, Format::Json).unwrap()).unwrap();
    assert!(json.contains("4.5") && json.contains("\"Prix\""), "{json}");
    let pdf = d.run(&fr, Format::Pdf).unwrap();
    assert!(std::fs::read(pdf).unwrap().starts_with(b"%PDF-"));
}

#[test]
fn spreadsheet_ids_keep_all_sixteen_digits() {
    let d = Dir::new("ids");
    let input = d.put("ids.json", "[[9007199254740993,-1234567890123456]]");
    let csv = std::fs::read_to_string(d.run(&input, Format::Csv).unwrap()).unwrap();
    assert_eq!(csv.trim(), "9007199254740993,-1234567890123456");
}

#[test]
fn data_formats_agree() {
    let d = Dir::new("data");
    let json = d.put("a.json", r#"{"titre":"é","n":3,"liste":[1,2.5,true],"objet":{"a":"b"}}"#);
    let read = |p: &Path| serde_json::from_str::<serde_json::Value>(&std::fs::read_to_string(p).unwrap()).unwrap();
    for mid in [Format::Yaml, Format::Toml] {
        let a = d.run(&json, mid).unwrap();
        assert_eq!(read(&d.run(&a, Format::Json).unwrap()), read(&json), "{mid:?}");
    }
}

#[test]
fn mixed_json_rows_keep_their_order() {
    let d = Dir::new("mixed");
    let input = d.put("mixed.json", r#"[1,{"id":2},[3,4]]"#);
    let tsv = std::fs::read_to_string(d.run(&input, Format::Tsv).unwrap()).unwrap();
    assert_eq!(tsv, "1\t\n\"{\"\"id\"\":2}\"\t\n3\t4\n");
}

#[test]
fn archives_are_repacked_and_stay_inside() {
    use std::io::{Read, Write};
    let d = Dir::new("archives");
    let zip = d.0.join("a.zip");
    let mut z = zip::ZipWriter::new(std::fs::File::create(&zip).unwrap());
    let o = zip::write::SimpleFileOptions::default();
    z.start_file("dossier/bonjour.txt", o).unwrap();
    z.write_all("salut".repeat(1000).as_bytes()).unwrap();
    z.start_file("../../dehors.txt", o).unwrap();
    z.write_all(b"x").unwrap();
    z.finish().unwrap();
    for mid in [Format::SevenZ, Format::Tar, Format::TarGz] {
        let a = d.run(&zip, mid).unwrap();
        assert_eq!(Format::detect(&a), Some(mid));
        let b = d.run(&a, Format::Zip).unwrap();
        let mut z = zip::ZipArchive::new(std::fs::File::open(b).unwrap()).unwrap();
        let mut s = String::new();
        z.by_name("dossier/bonjour.txt").unwrap().read_to_string(&mut s).unwrap();
        assert_eq!(s, "salut".repeat(1000), "{mid:?}");
        assert!(z.by_name("dehors.txt").is_ok(), "{mid:?}");
    }
}

#[test]
fn markdown_links_to_its_own_image_folder() {
    let d = Dir::new("linked");
    let png = d.0.join("pic.png");
    image::RgbImage::new(1, 1).save(&png).unwrap();
    let html = d.put("note #1%20(&amp;.html", r#"<img src="pic.png">"#);
    let existing = d.0.join("out/note #1%20(&amp;_images");
    std::fs::create_dir_all(&existing).unwrap();
    let md = d.run(&html, Format::Markdown).unwrap();
    let text = std::fs::read_to_string(&md).unwrap();
    let doc = muunna_core::doc::markdown::read(&text, Some(&md));
    assert_eq!(doc.images.len(), 1, "{text}");
    assert_eq!(*doc.images[0].data, std::fs::read(png).unwrap());
    assert_eq!(existing.read_dir().unwrap().count(), 0);
}

#[test]
fn nothing_is_replaced_and_nothing_is_left_behind() {
    let d = Dir::new("names");
    let md = d.put("a.md", "# un");
    let out = d.0.join("out");
    std::fs::create_dir_all(&out).unwrap();
    std::fs::write(out.join("a.html"), "à garder").unwrap();
    let b = d.run(&md, Format::Html).unwrap();
    assert_eq!(b.file_name().unwrap(), "a (2).html");
    assert_eq!(std::fs::read_to_string(out.join("a.html")).unwrap(), "à garder");
    let bad = d.put("b.docx", "pas un document");
    assert!(d.run(&bad, Format::Pdf).is_err());
    let left: Vec<_> = std::fs::read_dir(&out).unwrap().flatten().filter(|e| e.file_name().to_string_lossy().ends_with(".part")).collect();
    assert!(left.is_empty());
}

#[test]
fn damaged_files_fail_cleanly() {
    let d = Dir::new("damaged");
    let md = d.put("guide.md", GUIDE);
    for f in [Format::Pdf, Format::Docx, Format::Odt, Format::Epub, Format::Rtf, Format::Xlsx] {
        let src = if f == Format::Xlsx { d.run(&d.put("t.csv", "a,b\n1,2\n"), f) } else { d.run(&md, f) }.unwrap();
        let good = std::fs::read(&src).unwrap();
        let to = if f == Format::Xlsx { Format::Csv } else { Format::Html };
        for i in 0..24 {
            // Cut short, then a few bytes changed at regular places.
            let mut b = good.clone();
            if i < 8 {
                b.truncate(good.len() * i / 8);
            } else {
                let at = good.len() * (i - 8) / 16;
                for v in &mut b[at..(at + 7).min(good.len())] {
                    *v ^= 0x5a;
                }
            }
            let p = d.put(&format!("x{i}.{}", f.ext()), b);
            // Either outcome is fine, as long as it comes back.
            let _ = d.run(&p, to);
        }
    }
}

#[test]
fn hostile_html_stays_text() {
    let d = Dir::new("hostile");
    let deep = "<div>".repeat(20_000);
    let html = d.put(
        "a.html",
        format!("<script>alert(1)</script><a href=\"javascript:alert(2)\">clic</a><img src=\"http://127.0.0.1:9/x.png\" alt=\"image\"><p onclick=\"x()\">bon</p>{deep}"),
    );
    for to in [Format::Html, Format::Epub, Format::Docx, Format::Pdf, Format::Markdown] {
        if to == Format::Html {
            continue;
        }
        let out = d.run(&html, to).unwrap();
        let back = std::fs::read_to_string(d.run(&out, Format::Html).unwrap()).unwrap();
        assert!(!back.contains("javascript:") && !back.contains("alert(1)") && !back.contains("onclick"), "{to:?}");
        assert!(back.contains("bon"), "{to:?}");
    }
}

#[test]
fn pages_become_pictures() {
    let d = Dir::new("pages");
    let md = d.put("a.md", GUIDE);
    let pdf = d.run(&md, Format::Pdf).unwrap();
    let png = image::open(d.run(&pdf, Format::Png).unwrap()).unwrap().to_rgb8();
    // A4 at 150 dpi, white paper with ink on it.
    assert!((1239..=1241).contains(&png.width()) && (1752..=1755).contains(&png.height()), "{:?}", png.dimensions());
    assert_eq!(png.get_pixel(5, 5).0, [255; 3]);
    assert!(png.pixels().filter(|p| p.0[0] < 80).count() > 2000);
}

fn zipped(parts: &[(&str, &str)]) -> Vec<u8> {
    use std::io::Write;
    let mut z = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    for (name, data) in parts {
        z.start_file(*name, zip::write::SimpleFileOptions::default()).unwrap();
        z.write_all(data.as_bytes()).unwrap();
    }
    z.finish().unwrap().into_inner()
}

const NONE: Lost = Lost { charts: 0, equations: 0, scan: false };
const CHART: &str = r#"<a:graphicData uri="http://schemas.openxmlformats.org/drawingml/2006/chart"><c:chart xmlns:c="http://schemas.openxmlformats.org/drawingml/2006/chart" r:id="rId9"/></a:graphicData>"#;

#[test]
fn the_samples_lose_what_they_should() {
    let d = Dir::new("lost-samples");
    let sample = |name: &str| Path::new(env!("CARGO_MANIFEST_DIR")).join("../../samples").join(name);
    // LibreOffice draws the charts, when it is there.
    let alone = targets(Format::Ppt).is_empty();
    assert_eq!(d.lost(&sample("scan.pdf"), Format::Docx), Lost { scan: true, ..NONE });
    assert_eq!(d.lost(&sample("formula.docx"), Format::Pdf), Lost { equations: 1, ..NONE });
    assert_eq!(d.lost(&sample("chart.pptx"), Format::Pdf), Lost { charts: usize::from(alone), ..NONE });
    for (name, to) in [("guide.md", Format::Docx), ("rapport.docx", Format::Pdf), ("rapport.docx", Format::Html), ("slides.pptx", Format::Pdf), ("data.csv", Format::Pdf)] {
        assert_eq!(d.lost(&sample(name), to), NONE, "{name} -> {to:?}");
    }
}

#[test]
fn a_scan_says_that_its_text_cannot_be_edited() {
    let d = Dir::new("scan");
    let png = d.0.join("page.png");
    image::RgbImage::from_fn(850, 1100, |x, y| image::Rgb([if (x / 9 + y / 14) % 5 == 0 { 20 } else { 250 }; 3])).save(&png).unwrap();
    let scan = d.run(&png, Format::Pdf).unwrap();
    for to in [Format::Docx, Format::Html] {
        assert_eq!(d.lost(&scan, to), Lost { scan: true, ..NONE }, "{to:?}");
    }
    assert_eq!(d.lost(&scan, Format::Png), NONE, "a picture of a page is what was asked");
    // Text beside a picture as large as the page is text all the same.
    let page = d.put("page.html", "<p>Quelques mots à modifier.</p><img src=\"page.png\">");
    let page = d.run(&page, Format::Pdf).unwrap();
    assert_eq!(d.lost(&page, Format::Docx), NONE);
}

#[test]
fn equations_and_charts_of_word_are_counted() {
    let d = Dir::new("lost-word");
    let m = |inner: &str| format!("<w:p><m:oMath>{inner}</m:oMath></w:p>");
    let r = |t: &str| format!("<m:r><m:t>{t}</m:t></m:r>");
    let fraction = m(&format!("<m:f><m:num>{}</m:num><m:den>{}</m:den></m:f>", r("a+b"), r("c")));
    let drawing = |data: &str| format!("<w:p><w:r><w:drawing><wp:inline><wp:extent cx=\"2540000\" cy=\"1270000\"/><a:graphic>{data}</a:graphic></wp:inline></w:drawing></w:r></w:p>");
    let boxed = format!("<w:p><w:r><w:drawing><wp:inline><wp:extent cx=\"2540000\" cy=\"1270000\"/><a:graphic><a:graphicData><wps:wsp><wps:spPr/><wps:txbx><w:txbxContent>{}</w:txbxContent></wps:txbx><wps:bodyPr/></wps:wsp></a:graphicData></a:graphic></wp:inline></w:drawing></w:r></w:p>", fraction);
    let word = |name: &str, body: &str| {
        let names = [("w", "wordprocessingml/2006/main"), ("m", "officeDocument/2006/math"), ("a", "drawingml/2006/main"), ("wp", "drawingml/2006/wordprocessingDrawing"), ("r", "officeDocument/2006/relationships")];
        let names: String = names.iter().map(|(p, u)| format!(" xmlns:{p}=\"http://schemas.openxmlformats.org/{u}\"")).collect();
        let text = "<w:p><w:r><w:t>Des mots.</w:t></w:r></w:p>";
        d.put(name, zipped(&[("word/document.xml", &format!("<w:document{names} xmlns:wps=\"wps\"><w:body>{text}{body}</w:body></w:document>"))]))
    };
    // To PDF, page for page, and to the others through the common model.
    let both = |file: &Path, want: Lost| {
        for to in [Format::Pdf, Format::Png, Format::Html] {
            assert_eq!(d.lost(file, to), want, "{} -> {to:?}", file.display());
        }
    };
    both(&word("plain.docx", &m(&r("x=2"))), NONE);
    both(&word("fraction.docx", &fraction), Lost { equations: 1, ..NONE });
    both(&word("box.docx", &boxed), Lost { equations: 1, ..NONE });
    let chart = word("chart.docx", &format!("{}{fraction}{fraction}", drawing(CHART)));
    both(&chart, Lost { charts: 1, equations: 2, ..NONE });
    assert_eq!(d.lost(&chart, Format::Text), Lost { equations: 2, ..NONE }, "nobody expects a chart in plain text");
}

#[test]
fn charts_of_slides_and_workbooks_are_counted() {
    let d = Dir::new("lost-charts");
    let sample = include_bytes!("../../../samples/slides.pptx");
    let mut z = zip::ZipArchive::new(std::io::Cursor::new(sample)).unwrap();
    let mut deck = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    for i in 0..z.len() {
        use std::io::{Read, Write};
        let mut f = z.by_index(i).unwrap();
        let (name, mut data) = (f.name().unwrap().to_string(), Vec::new());
        f.read_to_end(&mut data).unwrap();
        // On a slide that shows, and on the one that is hidden.
        if name.starts_with("ppt/slides/slide") {
            let frame = format!("<p:graphicFrame><p:nvGraphicFramePr><p:cNvPr id=\"90\" name=\"Chart\"/><p:cNvGraphicFramePr/><p:nvPr/></p:nvGraphicFramePr><p:xfrm><a:off x=\"0\" y=\"0\"/><a:ext cx=\"2540000\" cy=\"2540000\"/></p:xfrm><a:graphic>{CHART}</a:graphic></p:graphicFrame></p:spTree>");
            let text = String::from_utf8(data).unwrap();
            let wanted = name.ends_with("slide2.xml") || text.contains("show=\"0\"");
            data = if wanted { text.replace("</p:spTree>", &frame) } else { text }.into_bytes();
        }
        deck.start_file(name, zip::write::SimpleFileOptions::default()).unwrap();
        deck.write_all(&data).unwrap();
    }
    let deck = d.put("deck.pptx", deck.finish().unwrap().into_inner());
    // LibreOffice draws the charts, when it is there.
    let alone = targets(Format::Ppt).is_empty();
    assert_eq!(d.lost(&deck, Format::Pdf), Lost { charts: usize::from(alone), ..NONE });
    assert_eq!(d.lost(&d.put("plain.pptx", sample), Format::Pdf), NONE);
    assert_eq!(d.lost(&deck, Format::Docx), Lost { charts: 1, ..NONE });

    let plain = d.run(&d.put("table.csv", "a,b\n1,2\n"), Format::Xlsx).unwrap();
    assert_eq!(d.lost(&plain, Format::Pdf), NONE);
    let mut book = zip::ZipWriter::new_append(std::io::Cursor::new(std::fs::read(&plain).unwrap())).unwrap();
    for part in ["xl/charts/chart1.xml", "xl/charts/style1.xml", "xl/charts/_rels/chart1.xml.rels"] {
        book.start_file(part, zip::write::SimpleFileOptions::default()).unwrap();
    }
    let book = d.put("chart.xlsx", book.finish().unwrap().into_inner());
    assert_eq!(d.lost(&book, Format::Ods), Lost { charts: 1, ..NONE });
    assert_eq!(d.lost(&book, Format::Csv), NONE);

    let object = |name: &str, content: &str| {
        let body = "<office:document-content xmlns:office=\"office\" xmlns:text=\"text\" xmlns:draw=\"draw\" xmlns:xlink=\"xlink\"><office:body><office:text><text:p>Mots <draw:frame><draw:object xlink:href=\"./Object 1\"/><draw:image xlink:href=\"./ObjectReplacements/Object 1\"/></draw:frame></text:p></office:text></office:body></office:document-content>";
        d.put(name, zipped(&[("content.xml", body), ("Object 1/content.xml", content)]))
    };
    let chart = object("chart.odt", "<office:document-content xmlns:office=\"office\" xmlns:chart=\"chart\"><office:body><office:chart><chart:chart/></office:chart></office:body></office:document-content>");
    assert_eq!(d.lost(&chart, Format::Pdf), Lost { charts: 1, ..NONE });
    let formula = object("formula.odt", "<math xmlns=\"http://www.w3.org/1998/Math/MathML\"><mi>x</mi></math>");
    assert_eq!(d.lost(&formula, Format::Docx), Lost { equations: 1, ..NONE });
}

/// A Word file made by hand: header, page number, title, list, table and two pages.
fn word_file() -> Vec<u8> {
    use std::io::Write;
    let w = "xmlns:w=\"http://schemas.openxmlformats.org/wordprocessingml/2006/main\" xmlns:r=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships\"";
    let p = |text: &str, props: &str, look: &str| format!("<w:p><w:pPr>{props}</w:pPr><w:r><w:rPr>{look}</w:rPr><w:t>{text}</w:t></w:r></w:p>");
    let long = "Une phrase assez longue pour remplir plusieurs lignes de la page et montrer que les mots restent à leur place. ".repeat(5);
    let mut body = p("Rapport de mesure", "<w:jc w:val=\"center\"/>", "<w:b/><w:color w:val=\"1F4E79\"/><w:sz w:val=\"36\"/>");
    body += &p(&long, "<w:spacing w:after=\"160\" w:line=\"276\" w:lineRule=\"auto\"/><w:jc w:val=\"both\"/>", "");
    body += &p(&long, "<w:ind w:left=\"720\"/>", "<w:i/>");
    let cell = |t: &str| format!("<w:tc><w:tcPr><w:tcW w:w=\"3000\" w:type=\"dxa\"/></w:tcPr>{}</w:tc>", p(t, "", ""));
    let edge = |s: &str| format!("<w:{s} w:val=\"single\" w:sz=\"4\" w:color=\"000000\"/>");
    let edges: String = ["top", "left", "bottom", "right", "insideH", "insideV"].iter().map(|s| edge(s)).collect();
    body += &format!("<w:tbl><w:tblPr><w:tblW w:w=\"6000\" w:type=\"dxa\"/><w:tblBorders>{edges}</w:tblBorders></w:tblPr><w:tblGrid><w:gridCol w:w=\"3000\"/><w:gridCol w:w=\"3000\"/></w:tblGrid><w:tr>{}{}</w:tr><w:tr>{}{}</w:tr></w:tbl>", cell("Produit"), cell("Prix"), cell("Clavier"), cell("49,90"));
    body += &p("Deuxième page", "<w:pageBreakBefore/>", "<w:sz w:val=\"28\"/>");
    body += &p(&long, "", "");
    let xml = "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>";
    let rel = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
    let parts = [
        ("[Content_Types].xml", format!("{xml}<Types xmlns=\"http://schemas.openxmlformats.org/package/2006/content-types\"><Default Extension=\"rels\" ContentType=\"application/vnd.openxmlformats-package.relationships+xml\"/><Default Extension=\"xml\" ContentType=\"application/xml\"/><Override PartName=\"/word/document.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml\"/><Override PartName=\"/word/header1.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.wordprocessingml.header+xml\"/></Types>")),
        ("_rels/.rels", format!("{xml}<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\"><Relationship Id=\"rId1\" Type=\"{rel}/officeDocument\" Target=\"word/document.xml\"/></Relationships>")),
        ("word/_rels/document.xml.rels", format!("{xml}<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\"><Relationship Id=\"rId1\" Type=\"{rel}/header\" Target=\"header1.xml\"/></Relationships>")),
        ("word/header1.xml", format!("{xml}<w:hdr {w}><w:p><w:r><w:t xml:space=\"preserve\">Atelier, page </w:t></w:r><w:fldSimple w:instr=\" PAGE \"><w:r><w:t>1</w:t></w:r></w:fldSimple></w:p></w:hdr>")),
        ("word/document.xml", format!("{xml}<w:document {w}><w:body>{body}<w:sectPr><w:headerReference w:type=\"default\" r:id=\"rId1\"/><w:pgSz w:w=\"12240\" w:h=\"15840\"/><w:pgMar w:top=\"1440\" w:right=\"1440\" w:bottom=\"1440\" w:left=\"1440\" w:header=\"720\" w:footer=\"720\" w:gutter=\"0\"/></w:sectPr></w:body></w:document>")),
    ];
    let mut z = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    for (name, data) in parts {
        z.start_file(name, zip::write::SimpleFileOptions::default()).unwrap();
        z.write_all(data.as_bytes()).unwrap();
    }
    z.finish().unwrap().into_inner()
}

/// The share of the ink of `a` that `b` has too, within a point or so.
fn same_ink(a: &Path, b: &Path) -> f64 {
    let (a, b) = (image::open(a).unwrap().to_luma8(), image::open(b).unwrap().to_luma8());
    assert_eq!(a.dimensions(), b.dimensions());
    let (w, h) = a.dimensions();
    let (mut all, mut hit) = (0u32, 0u32);
    for (x, y, p) in a.enumerate_pixels() {
        if p.0[0] > 128 {
            continue;
        }
        all += 1;
        let near = (y.saturating_sub(3)..(y + 4).min(h)).any(|v| (x.saturating_sub(3)..(x + 4).min(w)).any(|u| b.get_pixel(u, v).0[0] < 160));
        hit += u32::from(near);
    }
    hit as f64 / all.max(1) as f64
}

#[test]
fn word_and_pdf_keep_the_layout_both_ways() {
    let d = Dir::new("layout");
    let docx = d.put("rapport.docx", word_file());
    let pdf = d.run(&docx, Format::Pdf).unwrap();
    let pages = |file: &Path, to: &str| -> Vec<PathBuf> {
        let output = d.0.join(to).join("p.png");
        std::fs::create_dir_all(output.parent().unwrap()).unwrap();
        let job = Job { input: file.into(), output, to: Format::Png, options: Options::default() };
        convert(&job, &AtomicBool::new(false)).unwrap().files
    };
    let first = pages(&pdf, "one");
    assert_eq!(first.len(), 2, "a page break makes two pages");
    let back = d.run(&pdf, Format::Docx).unwrap();
    let again = {
        let p = d.0.join("retour.docx");
        std::fs::copy(&back, &p).unwrap();
        d.run(&p, Format::Pdf).unwrap()
    };
    let second = pages(&again, "two");
    assert_eq!(second.len(), 2, "the pages survive the way back");
    for (a, b) in first.iter().zip(&second) {
        let (x, y) = (same_ink(a, b), same_ink(b, a));
        assert!(x > 0.93 && y > 0.93, "same look: {x:.3} {y:.3}");
    }
    // Real paragraphs, a real table and a real header.
    let mut z = zip::ZipArchive::new(std::io::Cursor::new(std::fs::read(&back).unwrap())).unwrap();
    let mut part = |name: &str| std::io::read_to_string(z.by_name(name).unwrap()).unwrap();
    let body = part("word/document.xml");
    assert!(body.matches("<w:tr>").count() == 2 && body.contains("w:jc w:val=\"both\""), "table and justified text");
    assert!(body.matches("Une phrase assez longue").count() == 15, "whole paragraphs");
    assert!(part("word/header1.xml").contains(" PAGE "), "the number of the page is a field");
}

#[test]
fn files_of_all_kinds_become_one() {
    let d = Dir::new("merge");
    let (cancel, quiet) = (AtomicBool::new(false), |_| {});
    let join = |files: &[PathBuf], name: &str| {
        let out = d.0.join(name);
        merge::merge(files, Format::from_name(&out).unwrap(), &out, &cancel, &quiet)
    };
    let guide = d.put("Guide d'été.md", GUIDE);
    let page = d.run(&guide, Format::Pdf).unwrap();
    let drawing = d.put("draw.svg", r##"<svg xmlns="http://www.w3.org/2000/svg" width="80" height="60"><rect width="80" height="60" fill="#c00"/></svg>"##);
    let word = d.run(&d.put("second.txt", "Deuxième document"), Format::Docx).unwrap();
    // The same file twice is twice in the result.
    let whole = join(&[page.clone(), drawing.clone(), word, page.clone()], "whole.pdf").unwrap();
    let count = |p: &Path| lopdf::Document::load(p).unwrap().get_pages().len();
    assert_eq!(count(&whole), 2 * count(&page) + 2);
    let text = std::fs::read_to_string(d.run(&whole, Format::Text).unwrap()).unwrap();
    let (a, b, c) = (text.find("Un paragraphe").unwrap(), text.find("Deuxième").unwrap(), text.rfind("Un paragraphe").unwrap());
    assert!(a < b && b < c, "{text}");
    // One bookmark for each file, and what is stored twice is kept once.
    let doc = lopdf::Document::load(&whole).unwrap();
    let outlines = doc.catalog().unwrap().get(b"Outlines").and_then(|o| doc.dereference(o)).unwrap().1.as_dict().unwrap().clone();
    assert_eq!(outlines.get(b"Count").unwrap().as_i64().unwrap(), 4);
    let size = |p: &Path| std::fs::metadata(p).unwrap().len();
    assert!(size(&whole) < 2 * size(&page));

    let one = d.put("a.csv", "name,age\nAda,36\n");
    let two = d.put("b.csv", "name,age\nBob,41\n");
    let table = join(&[one.clone(), two.clone()], "all.csv").unwrap();
    assert_eq!(std::fs::read_to_string(&table).unwrap().lines().collect::<Vec<_>>(), ["name,age", "Ada,36", "Bob,41"]);
    let book = join(&[one.clone(), two], "all.xlsx").unwrap();
    let sheets = muunna_core::sheet::read(&book, Format::Xlsx).unwrap();
    assert_eq!(sheets.iter().map(|s| s.name.as_str()).collect::<Vec<_>>(), ["a", "b"]);

    // The file in the way is named, and nothing is written.
    let bad = d.put("bad.pdf", "%PDF-1.4 nothing");
    match join(&[page, bad], "no.pdf") {
        Err(Error::InFile { at: 1, name, .. }) => assert_eq!(name, "bad.pdf"),
        r => panic!("{r:?}"),
    }
    assert!(!d.0.join("no.pdf").exists());
    assert!(join(&[one, drawing], "no.csv").is_err());
}
