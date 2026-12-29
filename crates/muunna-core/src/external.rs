//! Optional programs found on the computer. Nothing here is required or shipped:
//! FFmpeg adds audio and video, LibreOffice adds the old Office formats and exact slides.

use crate::{Error, Format, Result};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

fn command(program: &Path) -> Command {
    #[allow(unused_mut)]
    let mut c = Command::new(program);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // CREATE_NO_WINDOW: no console flashing over the app.
        c.creation_flags(0x0800_0000);
    }
    c.stdin(Stdio::null());
    c
}

fn find(names: &[&str], places: &[PathBuf]) -> Option<PathBuf> {
    let mut dirs: Vec<PathBuf> = Vec::new();
    if let Some(d) = std::env::current_exe().ok().and_then(|e| e.parent().map(Path::to_path_buf)) {
        dirs.push(d);
    }
    // Only absolute folders: a program dropped in the current one must not run.
    dirs.extend(std::env::var_os("PATH").iter().flat_map(std::env::split_paths).filter(|p| p.is_absolute()));
    #[cfg(windows)]
    dirs.extend(registry_path().filter(|p| p.is_absolute()));
    dirs.extend_from_slice(places);
    dirs.iter().flat_map(|d| names.iter().map(move |n| d.join(n))).find(|p| p.is_file())
}

/// The PATH as it is now: a process keeps the one of its start, which lacks what was installed since.
#[cfg(windows)]
fn registry_path() -> impl Iterator<Item = PathBuf> {
    use windows::Win32::System::Registry::*;
    use windows::core::w;
    let machine = w!("SYSTEM\\CurrentControlSet\\Control\\Session Manager\\Environment");
    let read = |(root, key)| {
        // The longest value a variable can have.
        let mut text = vec![0u16; 32768];
        let mut size = (text.len() * 2) as u32;
        // SAFETY: the buffer has the size given. Names such as %USERPROFILE% come back replaced.
        let r = unsafe { RegGetValueW(root, key, w!("Path"), RRF_RT_REG_SZ, None, Some(text.as_mut_ptr().cast()), Some(&mut size)) };
        let end = text.iter().position(|c| *c == 0).filter(|_| r.is_ok()).unwrap_or(0);
        std::env::split_paths(&String::from_utf16_lossy(&text[..end])).collect::<Vec<_>>()
    };
    [(HKEY_LOCAL_MACHINE, machine), (HKEY_CURRENT_USER, w!("Environment"))].into_iter().flat_map(read)
}

/// Kept once found. While it is missing it is looked for again, at most once a second: it may be
/// installed at any time.
pub fn ffmpeg() -> Option<&'static Path> {
    static FOUND: OnceLock<PathBuf> = OnceLock::new();
    static MISSED: Mutex<Option<Instant>> = Mutex::new(None);
    if FOUND.get().is_none() {
        let mut missed = MISSED.lock().unwrap_or_else(|e| e.into_inner());
        if FOUND.get().is_none() && missed.is_none_or(|t| t.elapsed() > Duration::from_secs(1)) {
            // Apps started from the Finder do not get the PATH of the terminal.
            let places = ["/opt/homebrew/bin", "/usr/local/bin"].map(PathBuf::from);
            match find(if cfg!(windows) { &["ffmpeg.exe"] } else { &["ffmpeg"] }, &places) {
                Some(p) => drop(FOUND.set(p)),
                None => *missed = Some(Instant::now()),
            }
        }
    }
    FOUND.get().map(PathBuf::as_path)
}

pub fn libreoffice() -> Option<&'static Path> {
    static P: OnceLock<Option<PathBuf>> = OnceLock::new();
    P.get_or_init(|| {
        let mut places = vec![PathBuf::from("/Applications/LibreOffice.app/Contents/MacOS")];
        for v in ["ProgramFiles", "ProgramFiles(x86)"] {
            if let Some(d) = std::env::var_os(v) {
                places.push(Path::new(&d).join("LibreOffice").join("program"));
            }
        }
        find(if cfg!(windows) { &["soffice.exe"] } else { &["soffice", "libreoffice"] }, &places)
    })
    .as_deref()
}

/// A private folder, removed when dropped.
pub struct TempDir(pub PathBuf);

impl TempDir {
    pub fn new() -> Result<TempDir> {
        use std::sync::atomic::{AtomicU32, Ordering};
        static N: AtomicU32 = AtomicU32::new(0);
        let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos());
        let p = std::env::temp_dir().join(format!("muunna-{}-{}-{t:x}", std::process::id(), N.fetch_add(1, Ordering::Relaxed)));
        #[allow(unused_mut)]
        let mut b = std::fs::DirBuilder::new();
        #[cfg(unix)]
        std::os::unix::fs::DirBuilderExt::mode(&mut b, 0o700);
        b.create(&p)?;
        Ok(TempDir(p))
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn wait(mut c: Command, name: &'static str, cancelled: &dyn Fn() -> bool) -> Result<()> {
    let mut child = c.stdout(Stdio::null()).stderr(Stdio::piped()).spawn()?;
    let err = child.stderr.take();
    // Drained on the side: a full pipe would block the program.
    let log = std::thread::spawn(move || {
        let mut s = String::new();
        if let Some(mut e) = err {
            let mut b = Vec::new();
            let _ = std::io::Read::read_to_end(&mut e, &mut b);
            s = String::from_utf8_lossy(&b).into_owned();
        }
        s
    });
    let status = loop {
        if let Some(s) = child.try_wait()? {
            break s;
        }
        if cancelled() {
            let _ = child.kill();
            let _ = child.wait();
            return Err(Error::Cancelled);
        }
        std::thread::sleep(std::time::Duration::from_millis(15));
    };
    let log = log.join().unwrap_or_default();
    if status.success() {
        return Ok(());
    }
    let last = log.lines().rev().find(|l| !l.trim().is_empty()).unwrap_or("unknown error");
    Err(Error::Other(format!("{name}: {}", last.trim())))
}

/// Has LibreOffice write `to` next to a private copy, then returns the bytes.
pub fn office(src: &Path, to: Format, cancelled: &dyn Fn() -> bool) -> Result<Vec<u8>> {
    let exe = libreoffice().ok_or(Error::MissingTool("LibreOffice"))?;
    let tmp = TempDir::new()?;
    let ext = src.extension().and_then(|e| e.to_str()).unwrap_or("doc");
    let copy = tmp.0.join(format!("in.{ext}"));
    std::fs::copy(src, &copy)?;
    let profile = tmp.0.join("profile").to_string_lossy().replace('\\', "/").replace(' ', "%20");
    let mut c = command(exe);
    // A private profile lets it run while the user has LibreOffice open.
    c.arg(format!("-env:UserInstallation=file://{}{profile}", if cfg!(windows) { "/" } else { "" }))
        .args(["--headless", "--norestore", "--convert-to", to.ext(), "--outdir"])
        .arg(tmp.0.join("out"))
        .arg(&copy);
    wait(c, "LibreOffice", cancelled)?;
    std::fs::read(tmp.0.join("out").join(format!("in.{}", to.ext()))).map_err(|_| Error::Other("LibreOffice could not read this file".into()))
}

/// FFmpeg on one file: what goes before the input, then what goes after.
pub fn ffmpeg_run(before: &[String], src: &Path, args: &[String], out: &Path, cancelled: &dyn Fn() -> bool) -> Result<()> {
    let mut c = command(ffmpeg().ok_or(Error::MissingTool("FFmpeg"))?);
    // Playlists inside a file must not make FFmpeg open the network.
    c.args(["-hide_banner", "-loglevel", "error", "-nostdin", "-y", "-protocol_whitelist", "file,pipe,crypto,data"]);
    c.args(before).arg("-i").arg(src).args(args).arg(out);
    wait(c, "FFmpeg", cancelled)
}

/// What FFmpeg knows about a file, from the program that comes with it.
pub fn ffprobe(src: &Path, _cancelled: &dyn Fn() -> bool) -> Result<serde_json::Value> {
    let exe = ffmpeg().ok_or(Error::MissingTool("FFmpeg"))?;
    let beside = exe.with_file_name(if cfg!(windows) { "ffprobe.exe" } else { "ffprobe" });
    let mut c = command(&beside);
    c.args(["-v", "error", "-protocol_whitelist", "file,pipe,crypto,data", "-show_format", "-show_streams", "-of", "json"]).arg(src);
    let o = c.stdin(Stdio::null()).output().map_err(|_| Error::MissingTool("FFmpeg"))?;
    serde_json::from_slice(&o.stdout).map_err(crate::invalid)
}

pub fn media(src: &Path, out: &Path, to: Format, quality: u8, cancelled: &dyn Fn() -> bool) -> Result<()> {
    use crate::Kind;
    let mut all: Vec<String> = Vec::new();
    if to.kind() == Kind::Audio {
        all.push("-vn".into());
    }
    // 0..100 to a constant quality for the video encoders.
    let crf = (40 - quality.min(100) as i32 * 22 / 100).to_string();
    let args: Vec<&str> = match to {
        Format::Mp3 => vec!["-c:a", "libmp3lame", "-q:a", "2"],
        Format::M4a => vec!["-c:a", "aac", "-b:a", "192k", "-f", "ipod"],
        Format::Wav => vec!["-c:a", "pcm_s16le"],
        Format::Aiff => vec!["-c:a", "pcm_s16be"],
        Format::Flac => vec!["-c:a", "flac"],
        Format::Ogg => vec!["-c:a", "libvorbis", "-q:a", "6"],
        Format::Opus => vec!["-c:a", "libopus", "-b:a", "128k"],
        Format::Webm => vec!["-c:v", "libvpx-vp9", "-crf", &crf, "-b:v", "0", "-row-mt", "1", "-cpu-used", "4", "-c:a", "libopus"],
        Format::Gif => vec!["-vf", "fps=12,scale='min(640,iw)':-2:flags=lanczos,split[a][b];[a]palettegen[p];[b][p]paletteuse", "-loop", "0"],
        Format::Avi => vec!["-c:v", "mpeg4", "-q:v", "3", "-c:a", "libmp3lame"],
        _ => vec![
            "-c:v", "libx264", "-preset", "veryfast", "-crf", &crf, "-pix_fmt", "yuv420p", "-vf", "pad=ceil(iw/2)*2:ceil(ih/2)*2", "-c:a", "aac", "-b:a", "192k",
            "-movflags", "+faststart",
        ],
    };
    all.extend(args.into_iter().map(String::from));
    let muxer = match to {
        Format::Mkv => Some("matroska"),
        Format::Mov => Some("mov"),
        Format::Mp4 => Some("mp4"),
        Format::M4a => None,
        f => Some(f.ext()),
    };
    if let Some(m) = muxer {
        all.extend(["-f".into(), m.into()]);
    }
    ffmpeg_run(&[], src, &all, out, cancelled)
}

/// Decodes HEIC and AVIF with the codecs of the operating system.
pub fn system_image(path: &Path) -> Result<image::DynamicImage> {
    let tmp = TempDir::new()?;
    let png = tmp.0.join("out.png");
    #[cfg(target_os = "macos")]
    {
        let mut c = command(Path::new("/usr/bin/sips"));
        c.args(["-s", "format", "png"]).arg(path).arg("--out").arg(&png);
        wait(c, "macOS", &|| false)?;
    }
    #[cfg(windows)]
    wic::to_png(path, &png)?;
    #[cfg(not(any(target_os = "macos", windows)))]
    {
        let exe = ffmpeg().ok_or(Error::MissingTool("FFmpeg"))?;
        let mut c = command(exe);
        c.args(["-loglevel", "error", "-y", "-i"]).arg(path).args(["-frames:v", "1"]).arg(&png);
        wait(c, "FFmpeg", &|| false)?;
    }
    image::ImageReader::open(&png)?.decode().map_err(crate::invalid)
}

pub fn has_system_images() -> bool {
    cfg!(any(target_os = "macos", windows)) || ffmpeg().is_some()
}

#[cfg(windows)]
mod wic {
    //! Windows Imaging Component. HEIC needs the free "HEIF Image Extensions" from the Microsoft Store.
    use crate::{Error, Result};
    use std::path::Path;
    use windows::Win32::Foundation::GENERIC_WRITE;
    use windows::Win32::Graphics::Imaging::*;
    use windows::Win32::System::Com::*;
    use windows::core::HSTRING;

    pub fn to_png(src: &Path, out: &Path) -> Result<()> {
        let run = || -> windows::core::Result<()> {
            // SAFETY: plain COM calls on objects owned by this function.
            unsafe {
                let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
                let f: IWICImagingFactory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
                let d = f.CreateDecoderFromFilename(&HSTRING::from(src), None, windows::Win32::Foundation::GENERIC_READ, WICDecodeMetadataCacheOnDemand)?;
                let frame = d.GetFrame(0)?;
                let s = f.CreateStream()?;
                s.InitializeFromFilename(&HSTRING::from(out), GENERIC_WRITE.0)?;
                let e = f.CreateEncoder(&GUID_ContainerFormatPng, std::ptr::null())?;
                e.Initialize(&s, WICBitmapEncoderNoCache)?;
                let mut fe = None;
                e.CreateNewFrame(&mut fe, std::ptr::null_mut())?;
                let fe = fe.ok_or_else(windows::core::Error::empty)?;
                fe.Initialize(None)?;
                fe.WriteSource(&frame, std::ptr::null())?;
                fe.Commit()?;
                e.Commit()
            }
        };
        run().map_err(|e| Error::Other(format!("Windows could not read this picture (install \"HEIF Image Extensions\" from the Microsoft Store): {}", e.message())))
    }
}
