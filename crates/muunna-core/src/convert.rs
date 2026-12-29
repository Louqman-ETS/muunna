//! Which conversions exist, and how each one runs.

use crate::doc::*;
use crate::{Error, Fidelity, Format, Kind, Lost, Result, archive, data, external, image_conv, pdf, pdf_word, sheet, slides, word};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

#[derive(Clone, Copy, Debug)]
pub struct Options {
    /// 1 to 100, for the lossy picture and video formats.
    pub quality: u8,
    /// Resolution of the pictures made from pages.
    pub dpi: f32,
}

impl Default for Options {
    fn default() -> Self {
        Options { quality: 88, dpi: 150.0 }
    }
}

#[derive(Clone, Debug)]
pub struct Job {
    pub input: PathBuf,
    pub output: PathBuf,
    pub to: Format,
    pub options: Options,
}

#[derive(Clone, Debug)]
pub struct Outcome {
    /// Files written; the first one is the main result.
    pub files: Vec<PathBuf>,
    /// What the result does not hold, to be told.
    pub lost: Lost,
}

const DOCS: [Format; 8] = [
    Format::Pdf,
    Format::Docx,
    Format::Odt,
    Format::Html,
    Format::Markdown,
    Format::Epub,
    Format::Rtf,
    Format::Text,
];
const PAGES: [Format; 3] = [Format::Png, Format::Jpeg, Format::Webp];
const SHEETS: [Format; 4] = [Format::Xlsx, Format::Ods, Format::Csv, Format::Tsv];
const DATA: [Format; 3] = [Format::Json, Format::Yaml, Format::Toml];
const PICTURES: [Format; 11] = [
    Format::Png,
    Format::Jpeg,
    Format::Webp,
    Format::Avif,
    Format::Gif,
    Format::Tiff,
    Format::Bmp,
    Format::Ico,
    Format::Tga,
    Format::Qoi,
    Format::Ppm,
];
const ARCHIVES: [Format; 4] = [Format::Zip, Format::SevenZ, Format::Tar, Format::TarGz];
const AUDIO: [Format; 7] = [Format::Mp3, Format::M4a, Format::Wav, Format::Flac, Format::Ogg, Format::Opus, Format::Aiff];
const VIDEO: [Format; 6] = [Format::Mp4, Format::Mov, Format::Mkv, Format::Webm, Format::Avi, Format::Gif];

/// Everything `from` can become on this computer, the most useful targets first.
pub fn targets(from: Format) -> Vec<(Format, Fidelity)> {
    use Fidelity::*;
    let mut out: Vec<(Format, Fidelity)> = Vec::new();
    let mut add = |list: &[Format], f: Fidelity| {
        for t in list {
            if *t != from && !out.iter().any(|(o, _)| o == t) {
                out.push((*t, f));
            }
        }
    };
    match from {
        Format::Pdf => {
            add(&[Format::Docx], Rebuilt);
            add(&PAGES, Faithful);
            add(&DOCS, Approximate);
            add(&SHEETS, Approximate);
        }
        Format::Doc | Format::Ppt | Format::Odp => {
            if external::libreoffice().is_some() {
                add(&[Format::Pdf], Rebuilt);
                add(&PAGES, Rebuilt);
                if from == Format::Doc {
                    add(&DOCS, Rebuilt);
                }
            }
        }
        Format::Pptx => {
            add(&[Format::Pdf], if external::libreoffice().is_some() { Rebuilt } else { Approximate });
            add(&DOCS, Approximate);
            add(&PAGES, Approximate);
        }
        _ => match from.kind() {
            Kind::Document => {
                add(&[Format::Pdf, Format::Docx], Rebuilt);
                add(&DOCS, Rebuilt);
                add(&PAGES, Rebuilt);
                if matches!(from, Format::Docx | Format::Odt | Format::Html | Format::Markdown) {
                    add(&SHEETS, Approximate);
                }
            }
            Kind::Sheet => {
                add(&SHEETS, Faithful);
                add(&[Format::Pdf, Format::Json], Rebuilt);
                add(&[Format::Docx, Format::Html, Format::Markdown, Format::Yaml], Rebuilt);
            }
            Kind::Data => {
                add(&DATA, Faithful);
                add(&SHEETS, Rebuilt);
            }
            Kind::Image => {
                let readable = !matches!(from, Format::Heic | Format::Avif) || external::has_system_images();
                if readable {
                    add(&[Format::Png, Format::Jpeg, Format::Webp, Format::Pdf], Faithful);
                    add(&PICTURES, Faithful);
                    add(&[Format::Docx], Faithful);
                }
            }
            Kind::Archive => add(&ARCHIVES, Faithful),
            Kind::Audio => {
                if external::ffmpeg().is_some() {
                    add(&AUDIO, Faithful);
                }
            }
            Kind::Video => {
                if external::ffmpeg().is_some() {
                    add(&VIDEO, Faithful);
                    add(&AUDIO, Faithful);
                }
            }
        },
    }
    out
}

/// The result goes next to the source, or in `dir`, under a name that is still free.
pub fn default_output(input: &Path, to: Format, dir: Option<&Path>) -> PathBuf {
    let name = input.file_name().and_then(|n| n.to_str()).unwrap_or("file");
    let stem = name
        .strip_suffix(".tar.gz")
        .or_else(|| name.rsplit_once('.').map(|(s, _)| s))
        .filter(|s| !s.is_empty())
        .unwrap_or(name);
    let dir = dir.or(input.parent()).unwrap_or(Path::new(""));
    free_name(dir, stem, to.ext())
}

fn free_name(dir: &Path, stem: &str, ext: &str) -> PathBuf {
    let mut p = dir.join(format!("{stem}.{ext}"));
    let mut n = 2;
    while p.exists() {
        p = dir.join(format!("{stem} ({n}).{ext}"));
        n += 1;
    }
    p
}

/// Stages the complete result beside the destination before claiming a name.
/// An existing file is never replaced: the name gets a number instead.
pub(crate) struct Pending {
    pub tmp: PathBuf,
    out: PathBuf,
    done: bool,
}

impl Pending {
    pub fn new(out: &Path) -> Result<Pending> {
        use std::sync::atomic::AtomicU32;
        static N: AtomicU32 = AtomicU32::new(0);
        if let Some(d) = out.parent().filter(|d| !d.as_os_str().is_empty()) {
            std::fs::create_dir_all(d)?;
        }
        let name = out.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let tmp = out.with_file_name(format!(".{name}.{}-{}.part", std::process::id(), N.fetch_add(1, Ordering::Relaxed)));
        Ok(Pending { tmp, out: out.to_path_buf(), done: false })
    }

    pub fn commit(mut self) -> Result<PathBuf> {
        // Two conversions finishing together must not pick the same free name.
        let name = self.out.file_name().and_then(|n| n.to_str()).unwrap_or("file");
        let dot = name.strip_suffix(".tar.gz").map(str::len).or_else(|| name.rfind('.')).unwrap_or(name.len());
        let (stem, ext) = name.split_at(dot);
        let mut path = self.out.clone();
        let mut n = 2;
        loop {
            match rename_new(&self.tmp, &path) {
                Ok(()) => {
                    self.done = true;
                    return Ok(path);
                }
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists || path.is_dir() => {
                    path = self.out.with_file_name(format!("{stem} ({n}){ext}"));
                    n += 1;
                }
                Err(e) => return Err(e.into()),
            }
        }
    }
}

/// Publish the complete file only if another process has not claimed its name.
fn rename_new(from: &Path, to: &Path) -> std::io::Result<()> {
    #[cfg(windows)]
    {
        use windows::{Win32::Storage::FileSystem::MoveFileW, core::HSTRING};
        // Both names are in the same directory. Use verbatim paths beyond MAX_PATH.
        let from = std::fs::canonicalize(from)?;
        let to = from.with_file_name(to.file_name().ok_or(std::io::ErrorKind::InvalidInput)?);
        // SAFETY: both strings live through the call and MoveFileW never replaces a file.
        unsafe { MoveFileW(&HSTRING::from(from.as_path()), &HSTRING::from(to.as_path())) }.map_err(Into::into)
    }
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    {
        use rustix::fs::{CWD, RenameFlags, renameat_with};
        match renameat_with(CWD, from, CWD, to, RenameFlags::NOREPLACE) {
            Ok(()) => Ok(()),
            Err(e) => copy_if_unsupported(from, to, e),
        }
    }
    #[cfg(not(any(windows, target_os = "macos", target_os = "linux")))]
    {
        std::fs::hard_link(from, to)?;
        std::fs::remove_file(from)
    }
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
fn copy_if_unsupported(from: &Path, to: &Path, error: rustix::io::Errno) -> std::io::Result<()> {
    use rustix::io::Errno;
    use std::fs::File;
    use std::os::unix::fs::{MetadataExt, OpenOptionsExt};

    match error {
        Errno::NOTSUP | Errno::NOSYS => {}
        #[cfg(target_os = "macos")]
        Errno::OPNOTSUPP => {}
        #[cfg(target_os = "linux")]
        Errno::INVAL => {}
        _ => return Err(error.into()),
    }
    // macOS exFAT lacks exclusive rename. Claim the name across processes and
    // write only through that handle, even if the path changes during the copy.
    let mut src = File::open(from)?;
    let mut dst = File::options()
        .write(true)
        .create_new(true)
        .mode(src.metadata()?.mode() & 0o777)
        .open(to)?;
    // sync_all requests F_FULLFSYNC on macOS, another optional volume feature.
    let copied = std::io::copy(&mut src, &mut dst);
    let sync = || rustix::fs::fsync(&dst);
    if let Err(e) = copied.and_then(|_| rustix::io::retry_on_intr(sync).map_err(Into::into)) {
        if let (Ok(a), Ok(b)) = (dst.metadata(), std::fs::symlink_metadata(to))
            && (a.dev(), a.ino()) == (b.dev(), b.ino())
        {
            let _ = std::fs::remove_file(to);
        }
        return Err(e);
    }
    std::fs::remove_file(from)
}

#[test]
fn publishing_to_a_claimed_name_preserves_both_files() {
    let out = std::env::temp_dir().join("muunna.txt");
    let a = Pending::new(&out).unwrap();
    let b = Pending::new(&out).unwrap();
    std::fs::write(&a.tmp, "first").unwrap();
    std::fs::write(&b.tmp, "second").unwrap();
    assert_eq!(rename_new(&b.tmp, &a.tmp).unwrap_err().kind(), std::io::ErrorKind::AlreadyExists);
    assert_eq!(std::fs::read_to_string(&a.tmp).unwrap(), "first");
    assert_eq!(std::fs::read_to_string(&b.tmp).unwrap(), "second");

    #[cfg(any(target_os = "macos", target_os = "linux"))]
    {
        use rustix::io::Errno;
        use std::io::ErrorKind;
        let dest = Pending::new(&out).unwrap();
        let publish = |e| copy_if_unsupported(&a.tmp, &dest.tmp, e);
        assert_eq!(publish(Errno::ACCESS).unwrap_err().kind(), ErrorKind::PermissionDenied);
        publish(Errno::NOTSUP).unwrap();
        assert!(!a.tmp.exists());
        let collision = copy_if_unsupported(&b.tmp, &dest.tmp, Errno::NOTSUP);
        assert_eq!(collision.unwrap_err().kind(), ErrorKind::AlreadyExists);
        assert_eq!(std::fs::read_to_string(&dest.tmp).unwrap(), "first");
        assert_eq!(std::fs::read_to_string(&b.tmp).unwrap(), "second");
    }
}

impl Drop for Pending {
    fn drop(&mut self) {
        if !self.done {
            let _ = std::fs::remove_file(&self.tmp);
        }
    }
}

pub(crate) fn save(out: &Path, bytes: &[u8]) -> Result<PathBuf> {
    let p = Pending::new(out)?;
    std::fs::write(&p.tmp, bytes)?;
    p.commit()
}

/// Runs one conversion. `cancel` can be raised from another thread at any time.
pub fn convert(job: &Job, cancel: &AtomicBool) -> Result<Outcome> {
    let mut lost = Lost::default();
    // A damaged file must fail alone, not take the queue down with it.
    let run = std::panic::AssertUnwindSafe(|| convert_inner(job, cancel, &mut lost));
    let files = std::panic::catch_unwind(run).unwrap_or_else(|_| Err(Error::Invalid("unexpected content".into())))?;
    if matches!(job.to, Format::Text | Format::Csv | Format::Tsv) || job.to.kind() == Kind::Data {
        // Nobody expects a drawing there.
        lost.charts = 0;
    }
    Ok(Outcome { files, lost })
}

fn convert_inner(job: &Job, cancel: &AtomicBool, lost: &mut Lost) -> Result<Vec<PathBuf>> {
    let from = Format::detect(&job.input).ok_or(Error::UnknownFormat)?;
    let to = job.to;
    if from != to && !targets(from).iter().any(|(t, _)| *t == to) {
        return Err(match from.kind() {
            Kind::Audio | Kind::Video => Error::MissingTool("FFmpeg"),
            _ if matches!(from, Format::Doc | Format::Ppt | Format::Odp) => Error::MissingTool("LibreOffice"),
            _ => Error::Unsupported { from: from.label(), to: to.label() },
        });
    }
    let stop = || cancel.load(Ordering::Relaxed);
    let check = || if stop() { Err(Error::Cancelled) } else { Ok(()) };
    let one = |bytes: Vec<u8>| -> Result<Vec<PathBuf>> {
        check()?;
        Ok(vec![save(&job.output, &bytes)?])
    };
    let q = job.options.quality.clamp(1, 100);

    if from == to {
        let p = Pending::new(&job.output)?;
        std::fs::copy(&job.input, &p.tmp)?;
        return Ok(vec![p.commit()?]);
    }

    match (from.kind(), to.kind()) {
        (Kind::Audio | Kind::Video, _) => {
            let p = Pending::new(&job.output)?;
            external::media(&job.input, &p.tmp, to, q, &stop)?;
            Ok(vec![p.commit()?])
        }
        (Kind::Archive, _) => {
            let p = Pending::new(&job.output)?;
            archive::convert(&job.input, from, std::fs::File::create(&p.tmp)?, to, &stop)?;
            Ok(vec![p.commit()?])
        }
        (Kind::Image, Kind::Image) => {
            if (from, to) == (Format::Gif, Format::Webp)
                && let Some(b) = image_conv::gif_to_webp(&job.input, q)?
            {
                return one(b);
            }
            let img = image_conv::load(&job.input, from)?;
            check()?;
            one(image_conv::encode(&img, to, q)?)
        }
        (Kind::Image, _) => {
            let picture = page_picture(&job.input, from)?;
            check()?;
            if to == Format::Pdf {
                return one(pdf_write::from_images(&[picture])?);
            }
            let r = ImageRef { id: 0, width: None, height: None, alt: String::new() };
            let doc = Document { blocks: vec![Block::Image(r)], images: vec![picture], ..Default::default() };
            one(docx_write::write(&doc)?)
        }
        (Kind::Data, _) => {
            let v = data::parse(&text::decode(&std::fs::read(&job.input)?), from)?;
            if to.kind() == Kind::Data { one(data::write(&v, to)?.into_bytes()) } else { write_sheets(job, &data::to_sheets(&v)?) }
        }
        (Kind::Sheet, kind) => {
            let sheets = sheet::read(&job.input, from)?;
            lost.charts = sheet::charts(&job.input, from);
            check()?;
            match kind {
                Kind::Sheet => write_sheets(job, &sheets),
                Kind::Data => one(data::write(&data::from_sheets(&sheets), to)?.into_bytes()),
                _ => write_document(job, sheet::to_document(&sheets), &stop),
            }
        }
        (Kind::Document, Kind::Image) => {
            let bytes = if from == Format::Pdf {
                std::fs::read(&job.input)?
            } else if let Some(b) = office_pdf(job, from, &stop)? {
                b
            } else if let Some((b, l)) = page_pdf(job, from) {
                *lost = l;
                b
            } else {
                let doc = read_document(job, from, &stop)?;
                *lost = doc.lost;
                pdf_write::write(&doc)?
            };
            check()?;
            page_images(job, bytes, &stop)
        }
        (Kind::Document, _) => {
            if to == Format::Pdf
                && let Some(b) = office_pdf(job, from, &stop)?
            {
                return one(b);
            }
            if to == Format::Pdf
                && let Some((b, l)) = page_pdf(job, from)
            {
                *lost = l;
                return one(b);
            }
            if from == Format::Pdf && to == Format::Docx {
                let title = job.input.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
                let bytes = std::fs::read(&job.input)?;
                let made = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| pdf_word::write(bytes, &title, &stop)));
                match made {
                    Ok(Ok((b, l))) => {
                        *lost = l;
                        return one(b);
                    }
                    Ok(Err(e @ (Error::Cancelled | Error::NoText))) => return Err(e),
                    // Text without its places is better than nothing.
                    _ => {}
                }
            }
            let doc = read_document(job, from, &stop)?;
            check()?;
            // Text cannot be made out of a scan without character recognition.
            if from == Format::Pdf && matches!(to, Format::Text | Format::Markdown) && plain_blocks(&doc.blocks).trim().is_empty() {
                return Err(Error::NoText);
            }
            if to.kind() == Kind::Sheet {
                let sheets = sheet::from_document(&doc);
                return if sheets.is_empty() { Err(Error::NoTable) } else { write_sheets(job, &sheets) };
            }
            *lost = doc.lost;
            write_document(job, doc, &stop)
        }
    }
}

/// Slides and the old formats need a real layout engine when there is one.
fn office_pdf(job: &Job, from: Format, stop: &dyn Fn() -> bool) -> Result<Option<Vec<u8>>> {
    let needs = matches!(from, Format::Pptx | Format::Doc | Format::Ppt | Format::Odp);
    if !needs || external::libreoffice().is_none() {
        return Ok(None);
    }
    external::office(&job.input, Format::Pdf, stop).map(Some)
}

/// Word files keep their pages and presentations their slides; a file too unusual for that takes the common path.
fn page_pdf(job: &Job, from: Format) -> Option<(Vec<u8>, Lost)> {
    let make = match from {
        Format::Docx => word::to_pdf,
        Format::Pptx => slides::to_pdf,
        _ => return None,
    };
    make(std::fs::read(&job.input).ok()?).ok()
}

fn read_document(job: &Job, from: Format, stop: &(dyn Fn() -> bool + Sync)) -> Result<Document> {
    let p = &job.input;
    let bytes = std::fs::read(p)?;
    let mut doc = match from {
        Format::Markdown => markdown::read(&text::decode(&bytes), Some(p)),
        Format::Html => html_read::read(&text::decode(&bytes), Some(p)),
        Format::Text => text::read(&text::decode(&bytes)),
        Format::Docx => docx_read::read(bytes)?,
        Format::Odt | Format::Odp => odt::read(bytes)?,
        Format::Epub => epub::read(bytes)?,
        Format::Rtf => rtf::read(&bytes)?,
        Format::Pptx => pptx_read::read(bytes)?,
        Format::Pdf => pdf::read(bytes, stop)?,
        Format::Doc => docx_read::read(external::office(p, Format::Docx, stop)?)?,
        _ => return Err(Error::Unsupported { from: from.label(), to: job.to.label() }),
    };
    if doc.title().is_none() {
        doc.meta.title = p.file_stem().map(|s| s.to_string_lossy().into_owned());
    }
    Ok(doc)
}

fn write_document(job: &Job, doc: Document, _stop: &dyn Fn() -> bool) -> Result<Vec<PathBuf>> {
    let bytes = match job.to {
        Format::Pdf => pdf_write::write(&doc)?,
        Format::Docx => docx_write::write(&doc)?,
        Format::Odt => odt::write(&doc)?,
        Format::Epub => epub::write(&doc)?,
        Format::Html => html_write::write(&doc).into_bytes(),
        Format::Rtf => rtf::write(&doc).into_bytes(),
        Format::Text => text::write(&doc).into_bytes(),
        Format::Markdown => {
            if doc.images.is_empty() {
                return Ok(vec![save(&job.output, markdown::write(&doc, "").as_bytes())?]);
            }
            // Markdown cannot hold pictures: they go in a folder beside it.
            let stem = job.output.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
            let parent = job.output.parent().unwrap_or(Path::new(""));
            let mut folder = format!("{stem}_images");
            let mut n = 2;
            std::fs::create_dir_all(parent)?;
            // Claim the folder before writing its name into the document.
            while let Err(e) = std::fs::create_dir(parent.join(&folder)) {
                if e.kind() != std::io::ErrorKind::AlreadyExists {
                    return Err(e.into());
                }
                folder = format!("{stem}_images ({n})");
                n += 1;
            }
            let main = save(&job.output, markdown::write(&doc, &folder).as_bytes()).inspect_err(|_| {
                let _ = std::fs::remove_dir(parent.join(&folder));
            })?;
            let mut files = vec![main];
            for (i, p) in doc.images.iter().enumerate() {
                files.push(save(&parent.join(&folder).join(format!("image-{}.{}", i + 1, p.ext)), &p.data)?);
            }
            return Ok(files);
        }
        _ => return Err(Error::Unsupported { from: "document", to: job.to.label() }),
    };
    Ok(vec![save(&job.output, &bytes)?])
}

fn write_sheets(job: &Job, sheets: &[sheet::Sheet]) -> Result<Vec<PathBuf>> {
    match job.to {
        Format::Xlsx => Ok(vec![save(&job.output, &sheet::write_xlsx(sheets)?)?]),
        Format::Ods => Ok(vec![save(&job.output, &sheet::write_ods(sheets)?)?]),
        _ => {
            // CSV holds a single sheet: several sheets give several files.
            let filled: Vec<_> = sheets.iter().filter(|s| s.rows.iter().any(|r| !r.is_empty())).collect();
            if filled.len() <= 1 {
                let empty = sheet::Sheet::default();
                let b = sheet::write_csv(filled.first().copied().unwrap_or(&empty), job.to)?;
                return Ok(vec![save(&job.output, &b)?]);
            }
            let mut files = Vec::new();
            for s in filled {
                let safe: String = s.name.chars().map(|c| if "/\\:*?\"<>|".contains(c) || c.is_control() { '-' } else { c }).collect();
                files.push(save(&numbered(&job.output, &safe), &sheet::write_csv(s, job.to)?)?);
            }
            Ok(files)
        }
    }
}

fn numbered(out: &Path, suffix: &str) -> PathBuf {
    let stem = out.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let ext = out.extension().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    out.with_file_name(format!("{stem} - {suffix}.{ext}"))
}

fn page_images(job: &Job, bytes: Vec<u8>, stop: &(dyn Fn() -> bool + Sync)) -> Result<Vec<PathBuf>> {
    let pdf = pdf::open(bytes)?;
    let count = pdf.pages().len();
    if count == 0 {
        return Err(Error::Invalid("no page in this PDF".into()));
    }
    let digits = count.to_string().len();
    let files = Mutex::new(vec![PathBuf::new(); count]);
    pdf::render_pages(&pdf, job.options.dpi, stop, |i, img| {
        // The page is opaque, and three channels encode faster than four.
        let img = image::DynamicImage::from(img).to_rgb8().into();
        let b = image_conv::encode(&img, job.to, job.options.quality)?;
        let path = if count == 1 { job.output.clone() } else { numbered(&job.output, &format!("{:0digits$}", i + 1)) };
        let saved = save(&path, &b)?;
        files.lock().unwrap_or_else(|e| e.into_inner())[i] = saved;
        Ok(())
    })?;
    Ok(files.into_inner().unwrap_or_else(|e| e.into_inner()))
}

/// JPEG photos enter the PDF untouched, without a second loss of quality.
fn page_picture(path: &Path, from: Format) -> Result<Picture> {
    if matches!(from, Format::Jpeg | Format::Png) {
        let bytes = std::fs::read(path)?;
        let upright = {
            use image::ImageDecoder;
            image::ImageReader::new(std::io::Cursor::new(&bytes))
                .with_guessed_format()?
                .into_decoder()
                .ok()
                .and_then(|mut d| d.orientation().ok())
                .is_none_or(|o| o == image::metadata::Orientation::NoTransforms)
        };
        if upright && let Some(p) = Picture::load(bytes) {
            return Ok(p);
        }
    }
    let img = image_conv::load(path, from)?;
    let (data, ext) = if from == Format::Jpeg || from == Format::Heic {
        (image_conv::jpeg(&img, 95)?, "jpg")
    } else {
        (image_conv::encode(&img, Format::Png, 100)?, "png")
    };
    Ok(Picture { width: img.width(), height: img.height(), data: Arc::new(data), ext })
}

/// Formats that suit every given file, for a selection that may mix several types.
/// A file already in the chosen format is simply left alone.
pub fn common_targets(from: &[Format]) -> Vec<(Format, Fidelity)> {
    let mut kinds: Vec<Format> = from.to_vec();
    kinds.sort_unstable();
    kinds.dedup();
    let all: Vec<Vec<(Format, Fidelity)>> = kinds.iter().map(|f| targets(*f)).collect();
    let mut out: Vec<(Format, Fidelity)> = Vec::new();
    for (t, _) in all.iter().flatten() {
        if out.iter().any(|o| o.0 == *t) {
            continue;
        }
        let worst = kinds.iter().zip(&all).try_fold(Fidelity::Faithful, |w, (k, list)| {
            if k == t { Some(w) } else { list.iter().find(|l| l.0 == *t).map(|l| w.max(l.1)) }
        });
        if let Some(f) = worst {
            out.push((*t, f));
        }
    }
    out
}

/// Entries of the right-click menu, decided from the names alone: a menu has to open at once,
/// even on a slow network drive.
pub fn menu(files: &[PathBuf]) -> Menu {
    const LONGEST: usize = 9;
    let from: Option<Vec<Format>> = files.iter().map(|f| Format::from_name(f)).collect();
    let Some(from) = from.filter(|f| !f.is_empty()) else { return Menu::default() };
    Menu {
        formats: common_targets(&from).into_iter().map(|t| t.0).take(LONGEST).collect(),
        lighter: from.iter().all(|f| crate::compress::offered(*f)),
        merge: from.len() > 1 && !crate::merge::targets(&from).is_empty(),
    }
}

/// What the right-click menu offers for a selection.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Menu {
    pub formats: Vec<Format>,
    /// Whether the files can be made lighter.
    pub lighter: bool,
    /// Whether they can become one file.
    pub merge: bool,
}

impl Menu {
    pub fn is_empty(&self) -> bool {
        self.formats.is_empty() && !self.lighter && !self.merge
    }
}
