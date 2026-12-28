//! Puts a downloaded version in the place of this one.

#[cfg(windows)]
mod os {
    use std::path::Path;
    use std::process::Command;

    pub const SUFFIX: &str = "windows.exe";

    /// Installed for the user alone, in a folder of the user.
    pub fn replaceable() -> bool {
        std::env::current_exe().is_ok_and(|e| e.with_file_name("unins000.exe").exists())
    }

    pub fn prepare(_: &Path, _: &Path, _: &str) -> Result<(), String> {
        Ok(())
    }

    /// The installer replaces the files once this process has ended. Asked for by the user, it shows
    /// its progress; on its own, nothing. Nothing of Muunna runs any more, so it has no program to close: an
    /// antivirus that looks at a file for a moment must not stop it.
    pub fn install(file: &Path, dir: &Path, reopen: bool) -> std::io::Result<()> {
        Command::new(file)
            .args([if reopen { "/SILENT" } else { "/VERYSILENT" }, "/SUPPRESSMSGBOXES", "/NORESTART", "/NOCLOSEAPPLICATIONS", "/UPDATE=1"])
            .arg(format!("/REOPEN={}", i32::from(reopen)))
            .arg(format!("/LOG={}", dir.join("install.log").display()))
            .spawn()
            .map(drop)
    }

    pub fn reopen() {
        if let Ok(e) = std::env::current_exe() {
            let _ = Command::new(e).spawn();
        }
    }
}

#[cfg(target_os = "macos")]
mod os {
    use std::path::{Path, PathBuf};
    use std::process::{Command, Stdio};

    pub const SUFFIX: &str = "macos.dmg";

    fn app() -> Option<PathBuf> {
        let e = std::env::current_exe().ok()?.canonicalize().ok()?;
        e.ancestors().find(|p| p.extension().is_some_and(|x| x == "app")).map(Path::to_path_buf)
    }

    /// Not from the disk image, nor from the hidden copy macOS runs an app from until it is moved,
    /// nor where only an administrator may write.
    pub fn replaceable() -> bool {
        let Some(a) = app() else { return false };
        let s = a.to_string_lossy();
        if s.contains("/AppTranslocation/") || s.starts_with("/Volumes/") {
            return false;
        }
        let trial = a.with_file_name(format!(".muunna-{}", std::process::id()));
        std::fs::create_dir(&trial).and_then(|()| std::fs::remove_dir(&trial)).is_ok()
    }

    fn run(program: &str, args: &[&Path]) -> Result<String, String> {
        let o = Command::new(program).args(args).stdin(Stdio::null()).output().map_err(|e| e.to_string())?;
        if o.status.success() {
            return Ok(String::from_utf8_lossy(&o.stdout).trim().to_string());
        }
        Err(format!("{program}: {}", String::from_utf8_lossy(&o.stderr).trim()))
    }

    /// Takes the app out of the disk image and checks it, so that installing is only a change of name.
    pub fn prepare(file: &Path, dir: &Path, version: &str) -> Result<(), String> {
        let p = Path::new;
        let (disk, new) = (dir.join("disk"), dir.join("Muunna.app"));
        std::fs::create_dir_all(&disk).map_err(|e| e.to_string())?;
        run("/usr/bin/hdiutil", &[p("attach"), p("-quiet"), p("-nobrowse"), p("-readonly"), p("-mountpoint"), &disk, file])?;
        let copied = run("/usr/bin/ditto", &[&disk.join("Muunna.app"), &new]);
        let _ = run("/usr/bin/hdiutil", &[p("detach"), p("-quiet"), p("-force"), &disk]);
        copied?;
        run("/usr/bin/codesign", &[p("--verify"), p("--strict"), p("--deep"), &new])?;
        let plist = new.join("Contents/Info.plist");
        let found = run("/usr/bin/plutil", &[p("-extract"), p("CFBundleShortVersionString"), p("raw"), &plist])?;
        if found == version { Ok(()) } else { Err(format!("version {found} instead of {version}")) }
    }

    pub fn install(_: &Path, dir: &Path, again: bool) -> std::io::Result<()> {
        let app = app().ok_or(std::io::ErrorKind::NotFound)?;
        let new = dir.join("Muunna.app");
        run("/usr/bin/codesign", &[Path::new("--verify"), Path::new("--strict"), Path::new("--deep"), &new]).map_err(std::io::Error::other)?;
        let old = app.with_file_name(format!(".Muunna-old-{}.app", std::process::id()));
        std::fs::rename(&app, &old)?;
        // Another disk than the settings: copied instead.
        let placed = std::fs::rename(&new, &app).or_else(|_| run("/usr/bin/ditto", &[&new, &app]).map(drop).map_err(std::io::Error::other));
        if let Err(e) = placed {
            let _ = std::fs::remove_dir_all(&app);
            std::fs::rename(&old, &app)?;
            return Err(e);
        }
        let _ = std::fs::remove_dir_all(&old);
        if again {
            reopen();
        }
        Ok(())
    }

    /// Opens the app again as soon as this process has ended.
    pub fn reopen() {
        if let Some(a) = app_path_after_swap() {
            let _ = Command::new("/bin/sh")
                .args(["-c", "while kill -0 \"$0\" 2>/dev/null; do sleep 0.1; done; open \"$1\"", &std::process::id().to_string()])
                .arg(a)
                .spawn();
        }
    }

    /// The path this process was started from: `app` follows the file, which has moved meanwhile.
    fn app_path_after_swap() -> Option<PathBuf> {
        let first = PathBuf::from(std::env::args_os().next()?);
        first.ancestors().find(|p| p.extension().is_some_and(|x| x == "app") && p.is_absolute()).map(Path::to_path_buf).or_else(app)
    }
}

#[cfg(not(any(windows, target_os = "macos")))]
mod os {
    use std::path::Path;

    pub const SUFFIX: &str = "linux";

    pub fn replaceable() -> bool {
        false
    }
    pub fn prepare(_: &Path, _: &Path, _: &str) -> Result<(), String> {
        Ok(())
    }
    pub fn install(_: &Path, _: &Path, _: bool) -> std::io::Result<()> {
        Err(std::io::ErrorKind::Unsupported.into())
    }
    pub fn reopen() {}
}

pub use os::*;
