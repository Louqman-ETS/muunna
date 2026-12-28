//! From the names of fonts inside a PDF to the names that Word knows.

use super::scan::FontInfo;
use crate::doc::pdf_write;

/// Fonts made to have the widths of the usual ones, and names shortened in PDF files.
const KNOWN: &[(&str, &str)] = &[
    ("timesnewroman", "Times New Roman"),
    ("timesnewromanps", "Times New Roman"),
    ("times", "Times New Roman"),
    ("liberationserif", "Times New Roman"),
    ("nimbusromno9l", "Times New Roman"),
    ("nimbusroman", "Times New Roman"),
    ("tinos", "Times New Roman"),
    ("texgyretermes", "Times New Roman"),
    ("arial", "Arial"),
    ("helvetica", "Arial"),
    ("liberationsans", "Arial"),
    ("nimbussanl", "Arial"),
    ("nimbussans", "Arial"),
    ("arimo", "Arial"),
    ("texgyreheros", "Arial"),
    ("arialnarrow", "Arial Narrow"),
    ("couriernew", "Courier New"),
    ("couriernewps", "Courier New"),
    ("courier", "Courier New"),
    ("liberationmono", "Courier New"),
    ("nimbusmonl", "Courier New"),
    ("cousine", "Courier New"),
    ("calibri", "Calibri"),
    ("carlito", "Calibri"),
    ("calibrilight", "Calibri Light"),
    ("cambria", "Cambria"),
    ("caladea", "Cambria"),
    ("georgia", "Georgia"),
    ("verdana", "Verdana"),
    ("tahoma", "Tahoma"),
    ("trebuchet", "Trebuchet MS"),
    ("trebuchetms", "Trebuchet MS"),
    ("segoeui", "Segoe UI"),
    ("garamond", "Garamond"),
    ("palatinolinotype", "Palatino Linotype"),
    ("bookantiqua", "Book Antiqua"),
    ("centurygothic", "Century Gothic"),
    ("consolas", "Consolas"),
    ("comicsansms", "Comic Sans MS"),
    ("aptos", "Aptos"),
    ("candara", "Candara"),
    ("constantia", "Constantia"),
    ("corbel", "Corbel"),
    ("symbol", "Symbol"),
    ("wingdings", "Wingdings"),
];

fn squash(s: &str) -> String {
    s.chars().filter(|c| c.is_alphanumeric()).collect::<String>().to_lowercase()
}

/// The family to write, and whether its heights can be measured here.
pub fn family(f: &FontInfo) -> (String, bool) {
    let name = f.name.split_once('+').filter(|(a, _)| a.len() == 6).map_or(f.name.as_str(), |(_, b)| b);
    // The style follows a comma or a dash, or closes the name.
    let mut stem = name.split([',', '-']).next().unwrap_or(name).to_string();
    for end in ["PSMT", "MT", "PS", "BoldItalic", "Bold", "Italic", "Regular", "Medi", "Regu", "Roman"] {
        if let Some(s) = stem.strip_suffix(end).filter(|s| s.len() > 3) {
            stem = s.to_string();
        }
    }
    let key = squash(&stem);
    let light = name.to_lowercase().contains("light");
    if key == "calibri" && light {
        return ("Calibri Light".into(), true);
    }
    if let Some((_, n)) = KNOWN.iter().find(|(k, _)| *k == key) {
        // Fonts of the same measures stand for the most usual ones; the others must be here.
        let same = ["Times New Roman", "Arial", "Courier New", "Calibri", "Cambria"].contains(n);
        let here = same || pdf_write::fonts().book().contains_family(&n.to_lowercase());
        return ((*n).to_string(), here);
    }
    // A font of this computer.
    let book = pdf_write::fonts().book();
    if let Some((n, _)) = book.families().find(|(n, _)| squash(n) == key) {
        return (n.to_string(), true);
    }
    let other = if f.mono {
        "Courier New"
    } else if f.serif || key.starts_with("cm") || key.starts_with("sfrm") || key.starts_with("lmroman") {
        "Times New Roman"
    } else {
        "Arial"
    };
    (other.into(), true)
}

/// Whether the font of the file is the one that Word will use.
pub fn own(f: &FontInfo, family: &str) -> bool {
    squash(&f.name).contains(&squash(family.split(' ').next().unwrap_or(family)))
}
