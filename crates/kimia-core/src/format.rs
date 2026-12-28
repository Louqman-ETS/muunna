//! Known file formats and how to recognise them.

use std::path::Path;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Kind {
    Document,
    Sheet,
    Image,
    Data,
    Archive,
    Audio,
    Video,
}

/// How close the result is to the original.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Fidelity {
    /// Same content, nothing lost beyond what the target format can hold.
    Faithful,
    /// Content kept, layout rebuilt.
    Rebuilt,
    /// Best effort: check the result.
    Approximate,
}

macro_rules! formats {
    ($($id:ident $label:literal $kind:ident [$($ext:literal),+];)+) => {
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
        pub enum Format { $($id),+ }

        impl Format {
            pub const ALL: &'static [Format] = &[$(Format::$id),+];
            pub fn label(self) -> &'static str { match self { $(Format::$id => $label),+ } }
            pub fn kind(self) -> Kind { match self { $(Format::$id => Kind::$kind),+ } }
            pub fn extensions(self) -> &'static [&'static str] {
                match self { $(Format::$id => &[$($ext),+]),+ }
            }
        }
    };
}

formats! {
    Pdf "PDF" Document ["pdf"];
    Docx "Word" Document ["docx"];
    Odt "OpenDocument" Document ["odt"];
    Html "HTML" Document ["html", "htm", "xhtml"];
    Markdown "Markdown" Document ["md", "markdown", "mdown", "mkd"];
    Epub "EPUB" Document ["epub"];
    Rtf "RTF" Document ["rtf"];
    Text "Text" Document ["txt", "text", "log"];
    Pptx "PowerPoint" Document ["pptx"];
    Doc "Word 97" Document ["doc"];
    Ppt "PowerPoint 97" Document ["ppt"];
    Odp "OpenDocument slides" Document ["odp"];
    Xlsx "Excel" Sheet ["xlsx", "xlsm"];
    Xls "Excel 97" Sheet ["xls"];
    Xlsb "Excel binary" Sheet ["xlsb"];
    Ods "OpenDocument sheet" Sheet ["ods"];
    Csv "CSV" Sheet ["csv"];
    Tsv "TSV" Sheet ["tsv", "tab"];
    Json "JSON" Data ["json"];
    Yaml "YAML" Data ["yaml", "yml"];
    Toml "TOML" Data ["toml"];
    Png "PNG" Image ["png"];
    Jpeg "JPEG" Image ["jpg", "jpeg", "jpe", "jfif"];
    Webp "WebP" Image ["webp"];
    Avif "AVIF" Image ["avif"];
    Gif "GIF" Image ["gif"];
    Tiff "TIFF" Image ["tiff", "tif"];
    Bmp "BMP" Image ["bmp"];
    Ico "ICO" Image ["ico"];
    Tga "TGA" Image ["tga"];
    Qoi "QOI" Image ["qoi"];
    Ppm "PPM" Image ["ppm", "pgm", "pbm", "pnm"];
    Svg "SVG" Image ["svg", "svgz"];
    Heic "HEIC" Image ["heic", "heif"];
    Zip "ZIP" Archive ["zip"];
    SevenZ "7-Zip" Archive ["7z"];
    Tar "TAR" Archive ["tar"];
    TarGz "TAR.GZ" Archive ["tar.gz", "tgz"];
    Mp3 "MP3" Audio ["mp3"];
    M4a "M4A" Audio ["m4a", "aac"];
    Wav "WAV" Audio ["wav"];
    Flac "FLAC" Audio ["flac"];
    Ogg "OGG" Audio ["ogg", "oga"];
    Opus "Opus" Audio ["opus"];
    Aiff "AIFF" Audio ["aiff", "aif"];
    Mp4 "MP4" Video ["mp4", "m4v"];
    Mov "MOV" Video ["mov"];
    Mkv "MKV" Video ["mkv"];
    Webm "WebM" Video ["webm"];
    Avi "AVI" Video ["avi"];
}

impl Format {
    /// Main file extension, without the dot.
    pub fn ext(self) -> &'static str {
        self.extensions()[0]
    }

    pub fn from_ext(ext: &str) -> Option<Format> {
        let ext = ext.trim_start_matches('.').to_ascii_lowercase();
        Self::ALL.iter().copied().find(|f| f.extensions().contains(&ext.as_str()))
    }

    pub fn from_name(path: &Path) -> Option<Format> {
        let name = path.file_name()?.to_str()?.to_ascii_lowercase();
        if name.ends_with(".tar.gz") {
            return Some(Format::TarGz);
        }
        Self::from_ext(name.rsplit_once('.')?.1)
    }

    /// Recognises a file from its first bytes, then from its name.
    ///
    /// The content wins when it is unambiguous: a PNG renamed to `.jpg` is still read as a PNG.
    pub fn detect(path: &Path) -> Option<Format> {
        use std::io::Read;
        let by_name = Self::from_name(path);
        let mut head = Vec::with_capacity(1024);
        if let Ok(f) = std::fs::File::open(path) {
            let _ = f.take(1024).read_to_end(&mut head);
        }
        let by_magic = match head.as_slice() {
            h if h.starts_with(b"\x89PNG\r\n\x1a\n") => Some(Format::Png),
            h if h.starts_with(b"\xff\xd8\xff") => Some(Format::Jpeg),
            h if h.starts_with(b"GIF8") => Some(Format::Gif),
            h if h.starts_with(b"RIFF") && h.get(8..12) == Some(b"WEBP") => Some(Format::Webp),
            h if h.starts_with(b"II*\0") || h.starts_with(b"MM\0*") => Some(Format::Tiff),
            h if h.starts_with(b"%PDF-") => Some(Format::Pdf),
            h if h.starts_with(b"{\\rtf") => Some(Format::Rtf),
            h if h.starts_with(b"7z\xbc\xaf\x27\x1c") => Some(Format::SevenZ),
            h if h.get(4..8) == Some(b"ftyp") => match h.get(8..12) {
                Some(b"heic" | b"heix" | b"heif" | b"mif1" | b"hevc") => Some(Format::Heic),
                Some(b"avif" | b"avis") => Some(Format::Avif),
                _ => None,
            },
            _ => None,
        };
        by_magic.or(by_name)
    }
}
