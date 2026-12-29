//! Installs FFmpeg, only when the user asks for it.
//!
//! FFmpeg is not part of Muunna, which downloads nothing here: the package manager that is already on the
//! computer, winget or Homebrew, fetches FFmpeg and compares it with the fingerprint it knows. Without one,
//! the page of FFmpeg opens in the browser.

use muunna_core::external::{self, TempDir};
use std::fs::File;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

pub const PAGE: &str = "https://ffmpeg.org/download.html";

/// By what it can be installed on this computer.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Way {
    Winget,
    Homebrew,
    /// By the user, from the page of FFmpeg.
    Page,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Trouble {
    Cancelled,
    /// Homebrew would have to build it, for an hour or more.
    NotReady,
    Network,
    /// What the package manager answered.
    Failed(String),
    /// Nothing went wrong, but it is not where Muunna looks.
    NotFound,
}

/// Where things stand, shown with the explanation.
#[derive(Clone, Debug, Default, PartialEq)]
pub enum Setup {
    #[default]
    Offered,
    Installing,
    /// The page was opened: the rest is up to the user.
    Page,
    Failed(Trouble),
}

/// What the user can do about it, the main thing first.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Action {
    /// Ask, then install.
    Install,
    Stop,
    LookAgain,
    OpenPage,
}

impl Setup {
    pub fn actions(&self) -> &'static [Action] {
        match self {
            Setup::Offered => &[Action::Install],
            Setup::Installing => &[Action::Stop],
            Setup::Page | Setup::Failed(Trouble::NotFound) => &[Action::LookAgain, Action::OpenPage],
            Setup::Failed(Trouble::NotReady) => &[Action::OpenPage],
            Setup::Failed(_) => &[Action::Install, Action::OpenPage],
        }
    }
}

/// The package manager, at the place where its own installer puts it: a program with the same name
/// elsewhere in the PATH must not run.
fn manager() -> Option<(Way, PathBuf)> {
    if cfg!(windows) {
        let p = PathBuf::from(std::env::var_os("LOCALAPPDATA")?).join("Microsoft\\WindowsApps\\winget.exe");
        // An alias made by Windows, not a file that can be opened.
        return (p.is_absolute() && p.symlink_metadata().is_ok()).then_some((Way::Winget, p));
    }
    if cfg!(target_os = "macos") {
        return ["/opt/homebrew/bin/brew", "/usr/local/bin/brew"].map(PathBuf::from).into_iter().find(|p| p.is_file()).map(|p| (Way::Homebrew, p));
    }
    None
}

pub fn way() -> Way {
    manager().map_or(Way::Page, |m| m.0)
}

/// Runs until the end, or until `cancel` is raised. Uses the network.
pub fn install(cancel: &AtomicBool) -> Result<(), Trouble> {
    let done = match manager() {
        Some((Way::Winget, program)) => {
            let mut c = Command::new(program);
            // The exact package of the public source of Microsoft. Terms, if there ever were any, would stop
            // it here: nothing is accepted in the name of the user.
            c.args(["install", "--id", "Gyan.FFmpeg.Essentials", "--exact", "--source", "winget", "--disable-interactivity"]);
            run(c, cancel).map(drop)
        }
        Some((_, program)) => {
            let brew = |args: &[&str]| {
                let mut c = Command::new(&program);
                // Only what was asked for: the other programs of the user are not cleaned up on the way.
                c.args(args).envs(["HOMEBREW_NO_ASK", "HOMEBREW_NO_COLOR", "HOMEBREW_NO_EMOJI", "HOMEBREW_NO_ENV_HINTS", "HOMEBREW_NO_INSTALL_CLEANUP"].map(|n| (n, "1")));
                run(c, cancel)
            };
            // The name of the file it would take says whether there is one for this Mac.
            brew(&["--cache", "--formula", "ffmpeg"]).and_then(|file| {
                if !file.contains(".bottle.") {
                    return Err(Trouble::NotReady);
                }
                brew(&["install", "--formula", "ffmpeg"]).map(drop)
            })
        }
        None => Err(Trouble::NotFound),
    };
    // Whatever was answered, FFmpeg being there is what counts. It is looked for once a second.
    for _ in 0..if done.is_ok() { 15 } else { 1 } {
        if external::ffmpeg().is_some() {
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(200));
    }
    done.and(Err(Trouble::NotFound))
}

/// Gives back what the program wrote.
fn run(mut c: Command, cancel: &AtomicBool) -> Result<String, Trouble> {
    let failed = |e: &dyn std::fmt::Display| Trouble::Failed(e.to_string());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // CREATE_NO_WINDOW: no console flashing over the app.
        c.creation_flags(0x0800_0000);
    }
    // Homebrew starts other programs: together they can be stopped at once.
    #[cfg(unix)]
    std::os::unix::process::CommandExt::process_group(&mut c, 0);
    // Into files, that never fill up and do not break when Muunna is closed before the end.
    let dir = TempDir::new().map_err(|e| failed(&e))?;
    let (out, err) = (dir.0.join("out.txt"), dir.0.join("err.txt"));
    let file = |p| File::create(p).map_err(|e| failed(&e));
    let mut child = c.stdin(Stdio::null()).stdout(file(&out)?).stderr(file(&err)?).spawn().map_err(|e| failed(&e))?;
    let status = loop {
        if let Some(s) = child.try_wait().map_err(|e| failed(&e))? {
            break s;
        }
        if cancel.load(Ordering::Relaxed) {
            stop(&mut child);
            return Err(Trouble::Cancelled);
        }
        std::thread::sleep(Duration::from_millis(100));
    };
    let read = |p| String::from_utf8_lossy(&std::fs::read(p).unwrap_or_default()).into_owned();
    let (out, err) = (read(&out), read(&err));
    if status.success() {
        return Ok(out);
    }
    if offline(&out) || offline(&err) {
        return Err(Trouble::Network);
    }
    Err(Trouble::Failed(reason(&err).or_else(|| reason(&out)).unwrap_or_else(|| status.to_string())))
}

/// winget only gives the number of a network error of Windows (0x80072ee0 to 0x80072eff), and Homebrew the
/// one of curl: no address, no connection, too slow.
fn offline(log: &str) -> bool {
    ["0x80072ee", "0x80072ef", "curl: (6)", "curl: (7)", "curl: (28)"].iter().any(|n| log.to_ascii_lowercase().contains(n))
}

fn stop(child: &mut Child) {
    #[cfg(unix)]
    {
        // Like Ctrl+C in a terminal: Homebrew removes what it has not finished.
        let _ = Command::new("/bin/kill").args(["-INT", "--", &format!("-{}", child.id())]).status();
        for _ in 0..100 {
            if !matches!(child.try_wait(), Ok(None)) {
                return;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
    }
    let _ = child.kill();
    let _ = child.wait();
}

/// The line that says why: the one marked as an error, or the last one that is not a progress bar.
fn reason(log: &str) -> Option<String> {
    let lines = || log.split(['\r', '\n']).map(str::trim).filter(|l| l.chars().filter(|c| c.is_alphabetic()).count() > 3 && !l.contains(['█', '▒']));
    let line = lines().find_map(|l| l.strip_prefix("Error: ")).or_else(|| lines().last())?;
    Some(line.trim_end_matches(':').chars().take(200).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_reason_is_the_line_that_matters() {
        let brew = "==> Fetching ffmpeg\nError: The following directories are not writable by your user:\n/opt/homebrew/bin\n\nYou should run something\n";
        assert_eq!(reason(brew).as_deref(), Some("The following directories are not writable by your user"));
        let winget = "\r   - \r   \\ \r\n  ██████▒▒▒▒  17.0 MB /  113 MB\r\nInstaller hash does not match.\r\n  ██████████  100%\r\n";
        assert_eq!(reason(winget).as_deref(), Some("Installer hash does not match."));
        assert!(offline("0x80072EFD : unknown error") && offline("curl: (6) Could not resolve host: ghcr.io"));
        assert!(!offline(winget) && !offline(brew));
        assert_eq!(reason("  - \r\n 12 %"), None);
        assert_eq!(reason(&"é".repeat(500)).map(|r| r.chars().count()), Some(200));
    }

    #[cfg(unix)]
    #[test]
    fn a_program_is_heard_and_can_be_stopped() {
        let sh = |script: &str| {
            let mut c = Command::new("/bin/sh");
            c.args(["-c", script]);
            c
        };
        assert_eq!(run(sh("echo yes"), &AtomicBool::new(false)), Ok("yes\n".into()));
        assert_eq!(run(sh("echo 'Error: no room' >&2; exit 1"), &AtomicBool::new(false)), Err(Trouble::Failed("no room".into())));
        let start = std::time::Instant::now();
        assert_eq!(run(sh("sleep 30; echo late"), &AtomicBool::new(true)), Err(Trouble::Cancelled));
        assert!(start.elapsed() < Duration::from_secs(9));
        assert!(matches!(run(Command::new("/nowhere/brew"), &AtomicBool::new(false)), Err(Trouble::Failed(_))));
    }
}
