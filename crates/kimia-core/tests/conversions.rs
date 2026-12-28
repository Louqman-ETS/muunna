//! Runs real conversions on files made on the spot, then reads the results back.

use kimia_core::{Error, Format, Job, Kind, Options, convert, default_output, targets};
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;

struct Dir(PathBuf);

impl Dir {
    fn new(name: &str) -> Dir {
        let d = std::env::temp_dir().join(format!("kimia-it-{}-{name}", std::process::id()));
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
fn spreadsheets_keep_their_values() {
    let d = Dir::new("sheets");
    let csv = d.put("a.csv", "Nom,Montant,Code,Date\nÉlodie,1234.5,007,2026-01-31\n\"Dupont, Jean\",-3,12,\n");
    for mid in [Format::Xlsx, Format::Ods, Format::Tsv, Format::Json, Format::Yaml] {
        let a = d.run(&csv, mid).unwrap();
        let b = d.run(&a, Format::Csv).unwrap();
        let text = std::fs::read_to_string(b).unwrap();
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
