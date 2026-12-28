//! Automatic updates, from the releases of the GitHub repository of the app.
//!
//! The repository is private: the user gives, once, a key that can only read it. The key stays in the
//! vault of the system and only ever goes to GitHub. A new version is downloaded in the background,
//! compared with the fingerprint GitHub gives, and installed when nothing of Kimia is running.

mod net;
mod system;
mod vault;

use crate::model::config_dir;
use sha2::{Digest, Sha256};
use std::fs::{self, File};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::{SystemTime, UNIX_EPOCH};

/// The two settings below only change in the builds that try updates against a local server.
const API: &str = match option_env!("KIMIA_API") {
    Some(a) => a,
    None => "https://api.github.com/repos/Louqman-ETS/kimia",
};
pub const VERSION: &str = match option_env!("KIMIA_AS") {
    Some(v) => v,
    None => env!("CARGO_PKG_VERSION"),
};

/// The page of GitHub that makes a key, already filled in: a year, reading only.
pub const KEY_PAGE: &str = "https://github.com/settings/personal-access-tokens/new?name=Kimia&description=Updates%20of%20Kimia&target_name=Louqman-ETS&expires_in=366&contents=read";

const HOUR: u64 = 3600;
/// An installation that fails this many times is left to the user.
const TRIES: u32 = 3;

/// Asked once: on macOS it writes beside the app to know.
static REPLACEABLE: OnceLock<bool> = OnceLock::new();

pub type Version = (u32, u32, u32);

fn version(s: &str) -> Option<Version> {
    let mut n = s.strip_prefix('v').unwrap_or(s).split('.').map(|p| p.parse().ok());
    let v = (n.next()??, n.next()??, n.next()??);
    n.next().is_none().then_some(v)
}

fn current() -> Version {
    version(VERSION).unwrap_or_default()
}

#[derive(Clone, Debug, PartialEq)]
pub enum State {
    /// No key was given.
    Off,
    UpToDate,
    /// Downloaded and checked: installed when the app is left.
    Ready(String),
    /// Downloaded, but Kimia may not replace itself where it is.
    ByHand(String, PathBuf),
    /// GitHub no longer accepts the key.
    Refused,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Trouble {
    /// Wrong or expired key.
    Key,
    /// The key is right but does not open the repository.
    Repository,
    Network(String),
    /// The file is not the one GitHub announces.
    Damaged,
    Install(String),
}

impl From<std::io::Error> for Trouble {
    fn from(e: std::io::Error) -> Self {
        Trouble::Install(e.to_string())
    }
}

type Result<T> = std::result::Result<T, Trouble>;

fn folder() -> Option<PathBuf> {
    Some(config_dir()?.join("updates"))
}

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

/// Held while Kimia works: nothing is replaced under a conversion or an open window.
pub struct Busy(#[allow(dead_code)] Option<File>);

pub fn busy() -> Busy {
    let f = lock_file("busy.lock").filter(|f| f.lock_shared().is_ok());
    Busy(f)
}

fn lock_file(name: &str) -> Option<File> {
    let d = config_dir()?;
    fs::create_dir_all(&d).ok()?;
    File::options().create(true).write(true).truncate(false).open(d.join(name)).ok()
}

fn alone(name: &str) -> Option<File> {
    lock_file(name).filter(|f| f.try_lock().is_ok())
}

/// A downloaded version, described in `ready.txt`.
#[derive(Clone, Debug, PartialEq)]
struct Ready {
    version: Version,
    file: PathBuf,
    sha256: String,
}

fn name(v: Version) -> String {
    format!("{}.{}.{}", v.0, v.1, v.2)
}

fn file_name(v: Version) -> String {
    format!("Kimia-{}-{}", name(v), system::SUFFIX)
}

fn ready(dir: &Path) -> Option<Ready> {
    let s = fs::read_to_string(dir.join("ready.txt")).ok()?;
    let (v, sha) = s.trim().split_once(' ')?;
    let version = version(v)?;
    let r = Ready { version, file: dir.join(file_name(version)), sha256: sha.into() };
    (version > current() && r.file.is_file()).then_some(r)
}

fn tries(dir: &Path) -> u32 {
    fs::read_to_string(dir.join("tries.txt")).ok().and_then(|s| s.trim().parse().ok()).unwrap_or(0)
}

/// What is known without asking the network.
pub fn state() -> State {
    let Some(dir) = folder().filter(|d| d.join("on.txt").exists()) else { return State::Off };
    if dir.join("refused.txt").exists() {
        return State::Refused;
    }
    match ready(&dir) {
        Some(r) if tries(&dir) >= TRIES || !*REPLACEABLE.get_or_init(system::replaceable) => State::ByHand(name(r.version), r.file),
        Some(r) => State::Ready(name(r.version)),
        None => State::UpToDate,
    }
}

fn due(dir: &Path) -> bool {
    let next: u64 = fs::read_to_string(dir.join("next.txt")).ok().and_then(|s| s.trim().parse().ok()).unwrap_or(0);
    // A clock set back must not stop the updates.
    !(now()..now() + 24 * HOUR).contains(&next)
}

/// Whether a background run would have something to do.
pub fn wanted() -> bool {
    match state() {
        State::Off => false,
        State::Ready(_) => true,
        _ => folder().is_some_and(|d| due(&d)),
    }
}

/// Looks for a new version and downloads it. Without `force`, only a few times a day.
pub fn check(force: bool) -> std::result::Result<State, Trouble> {
    let (Some(dir), Some(key)) = (folder().filter(|d| d.join("on.txt").exists()), vault::load()) else { return Ok(State::Off) };
    if !force && !due(&dir) {
        return Ok(state());
    }
    // Another Kimia is already on it.
    let Some(_lock) = alone("update.lock") else { return Ok(state()) };
    let r = look(&key, &dir);
    let wait = if r.is_ok() { 6 * HOUR } else { HOUR };
    let _ = fs::write(dir.join("next.txt"), (now() + wait).to_string());
    match r {
        Err(Trouble::Key | Trouble::Repository) => fs::write(dir.join("refused.txt"), "")?,
        Ok(()) => drop(fs::remove_file(dir.join("refused.txt"))),
        _ => {}
    }
    r.map(|()| state())
}

/// Turns the updates on with a key, after trying it.
pub fn connect(key: &str) -> std::result::Result<State, Trouble> {
    let key = key.trim();
    // Also keeps anything but a key out of the request.
    if !(20..=255).contains(&key.len()) || !key.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_') {
        return Err(Trouble::Key);
    }
    let dir = folder().ok_or(Trouble::Install("no folder".into()))?;
    fs::create_dir_all(&dir)?;
    releases(key, &dir)?;
    vault::save(key).map_err(Trouble::Install)?;
    fs::write(dir.join("on.txt"), "")?;
    let _ = fs::remove_file(dir.join("refused.txt"));
    // The key works: what follows may fail without turning the updates off.
    Ok(check(true).unwrap_or_else(|_| state()))
}

pub fn disconnect() {
    vault::forget();
    if let Some(d) = folder() {
        let _ = fs::remove_dir_all(d);
    }
}

/// What GitHub offers for this system.
#[derive(Clone, Debug, PartialEq)]
struct Offer {
    version: Version,
    url: String,
    size: u64,
    sha256: String,
}

fn releases(key: &str, dir: &Path) -> Result<Vec<u8>> {
    let to = dir.join("releases.json");
    match net::fetch(&format!("{API}/releases?per_page=20"), Some(key), "application/vnd.github+json", &to)? {
        200 => {}
        401 => return Err(Trouble::Key),
        403 | 404 => return Err(Trouble::Repository),
        n => return Err(Trouble::Network(format!("GitHub: {n}"))),
    }
    let r = fs::read(&to)?;
    let _ = fs::remove_file(to);
    Ok(r)
}

/// The newest release that has a file for this system.
fn best(json: &[u8]) -> Result<Option<Offer>> {
    let list: serde_json::Value = serde_json::from_slice(json).map_err(|e| Trouble::Network(e.to_string()))?;
    let offers = list.as_array().into_iter().flatten().filter(|r| r["draft"] == false).filter_map(|r| {
        let version = version(r["tag_name"].as_str()?)?;
        let a = r["assets"].as_array()?.iter().find(|a| a["name"].as_str() == Some(&file_name(version)) && a["state"] == "uploaded")?;
        let sha256 = a["digest"].as_str()?.strip_prefix("sha256:")?.to_ascii_lowercase();
        Some(Offer { version, url: format!("{API}/releases/assets/{}", a["id"].as_u64()?), size: a["size"].as_u64()?, sha256 })
    });
    Ok(offers.max_by_key(|o| o.version))
}

fn look(key: &str, dir: &Path) -> Result<()> {
    let offer = best(&releases(key, dir)?)?.filter(|o| o.version > current());
    let Some(o) = offer else {
        // Nothing newer: what was installed can go.
        clean(dir);
        return Ok(());
    };
    if ready(dir).is_some_and(|r| r.version == o.version) {
        return Ok(());
    }
    clean(dir);
    let part = dir.join("new.part");
    match net::fetch(&o.url, Some(key), "application/octet-stream", &part)? {
        200 => {}
        n => return Err(Trouble::Network(format!("GitHub: {n}"))),
    }
    if fs::metadata(&part)?.len() != o.size || fingerprint(&part)? != o.sha256 {
        let _ = fs::remove_file(part);
        return Err(Trouble::Damaged);
    }
    let file = dir.join(file_name(o.version));
    fs::rename(part, &file)?;
    system::prepare(&file, dir, &name(o.version)).map_err(Trouble::Install)?;
    fs::write(dir.join("ready.txt"), format!("{} {}", name(o.version), o.sha256))?;
    Ok(())
}

fn clean(dir: &Path) {
    for e in fs::read_dir(dir).into_iter().flatten().flatten() {
        let p = e.path();
        let settings = ["on.txt", "next.txt", "refused.txt"].iter().any(|n| p.ends_with(n));
        if !settings {
            let _ = if p.is_dir() { fs::remove_dir_all(p) } else { fs::remove_file(p) };
        }
    }
}

fn fingerprint(p: &Path) -> std::io::Result<String> {
    let (mut f, mut h, mut b) = (File::open(p)?, Sha256::new(), vec![0; 1 << 20]);
    loop {
        match f.read(&mut b)? {
            0 => break,
            n => h.update(&b[..n]),
        }
    }
    Ok(h.finalize().iter().map(|b| format!("{b:02x}")).collect())
}

/// Installs the downloaded version, if there is one and nothing of Kimia is running.
/// This process must end right after a `true`.
pub fn install(reopen: bool) -> bool {
    let State::Ready(_) = state() else { return false };
    let Some(dir) = folder() else { return false };
    let (Some(_lock), Some(_busy)) = (alone("update.lock"), alone("busy.lock")) else { return false };
    let Some(r) = ready(&dir) else { return false };
    // It may have waited for days in a folder: compared again just before its use.
    if fingerprint(&r.file).ok() != Some(r.sha256.clone()) {
        clean(&dir);
        return false;
    }
    let _ = fs::write(dir.join("tries.txt"), (tries(&dir) + 1).to_string());
    system::install(&r.file, &dir, reopen).is_ok()
}

/// Called once the window is closed.
pub fn leave(reopen: bool) {
    if install(reopen) {
        return;
    }
    if reopen {
        system::reopen();
    } else {
        // Closed in the middle of a check or a download: another process finishes them.
        start_background();
    }
}

/// `Kimia --update`: a background run after a conversion from the right-click menu, or once the window is closed.
pub fn background() {
    // The process that started this one may still be leaving.
    for _ in 0..50 {
        if alone("update.lock").is_some() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(200));
    }
    if check(false).is_ok() {
        install(false);
    }
}

/// Starts `Kimia --update` if there is something to do.
pub fn start_background() {
    if wanted() && let Ok(exe) = std::env::current_exe() {
        let _ = std::process::Command::new(exe).arg("--update").spawn();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_compare_as_numbers() {
        assert_eq!(version("v0.10.2"), Some((0, 10, 2)));
        assert!(version("0.10.0") > version("0.9.9"));
        for bad in ["", "v1", "1.2", "1.2.3.4", "1.2.3-test", "a.b.c"] {
            assert_eq!(version(bad), None, "{bad}");
        }
    }

    #[test]
    fn takes_the_newest_release_that_has_a_file_for_this_system() {
        let asset = |v: &str, id: u32| {
            format!(r#"{{"id":{id},"name":"Kimia-{v}-{}","state":"uploaded","size":3,"digest":"sha256:AB","url":"https://elsewhere.example/x"}}"#, system::SUFFIX)
        };
        let release = |v: &str, draft: bool, assets: &str| format!(r#"{{"tag_name":"v{v}","draft":{draft},"assets":[{assets}]}}"#);
        let all = [
            release("0.9.0", false, &asset("0.9.0", 1)),
            release("0.10.0", false, &asset("0.10.0", 2)),
            release("0.11.0", false, r#"{"id":3,"name":"Kimia-0.11.0-other.zip","state":"uploaded","size":3,"digest":"sha256:ab"}"#),
            release("0.12.0", true, &asset("0.12.0", 4)),
        ];
        let o = best(format!("[{}]", all.join(",")).as_bytes()).unwrap().unwrap();
        assert_eq!((o.version, o.sha256.as_str()), ((0, 10, 0), "ab"));
        // The address is ours, whatever the answer says.
        assert_eq!(o.url, format!("{API}/releases/assets/2"));
        assert_eq!(best(b"[]"), Ok(None));
        assert!(best(b"<html>").is_err());
    }

    #[test]
    fn refuses_what_is_not_a_key() {
        for bad in ["", "abc", "github_pat_\r\nHost: evil.example", "github_pat_with a space inside"] {
            assert_eq!(connect(bad), Err(Trouble::Key));
        }
    }

    /// `packaging/update-server.py` must be running, see `packaging/windows/update.ps1`.
    #[test]
    #[ignore]
    fn downloads_from_the_trial_server() {
        let dir = std::env::temp_dir().join(format!("kimia-update-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        assert_eq!(look("github_pat_00000000000000000000", &dir), Err(Trouble::Key));
        assert_eq!(look("github_pat_11111111111111111111", &dir), Ok(()));
        let r = ready(&dir).unwrap();
        assert_eq!(fingerprint(&r.file).unwrap(), r.sha256);
        fs::remove_dir_all(dir).unwrap();
    }

    /// With a key for the real repository in KIMIA_KEY, built with KIMIA_AS=0.0.1.
    #[test]
    #[ignore]
    fn downloads_from_the_private_repository() {
        let dir = std::env::temp_dir().join(format!("kimia-github-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        assert!(matches!(look("github_pat_00000000000000000000", &dir), Err(Trouble::Key)));
        assert_eq!(look(&std::env::var("KIMIA_KEY").unwrap(), &dir), Ok(()));
        let r = ready(&dir).unwrap();
        println!("version {:?}, {} bytes", r.version, fs::metadata(&r.file).unwrap().len());
        assert_eq!(fingerprint(&r.file).unwrap(), r.sha256);
        fs::remove_dir_all(dir).unwrap();
    }
}
