//! "Convert" in the short right-click menu of Windows 11: `Muunna.exe --short-menu` and `--no-short-menu`.
//!
//! The package `MuunnaMenu.msix` tells Windows about `muunna_shell.dll`. It is not signed, so Windows wants
//! an administrator to add it: this program starts itself again with these rights, and only for that.
//! No script is used: PowerShell would show a terminal over the screen of the user.

use super::{dialogs, menu};
use muunna_app::text;
use std::path::Path;
use windows::Foundation::Uri;
use windows::Management::Deployment::{AddPackageOptions, DeploymentResult, PackageManager};
use windows::Win32::Foundation::{CloseHandle, HANDLE};
use windows::Win32::Security::{GetTokenInformation, TOKEN_ELEVATION, TOKEN_QUERY, TokenElevation};
use windows::Win32::System::Diagnostics::ToolHelp::*;
use windows::Win32::System::RemoteDesktop::ProcessIdToSessionId;
use windows::Win32::System::Threading::*;
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::SW_HIDE;
use windows::core::{HSTRING, PCWSTR, Result, w};

const NAME: &str = "Muunna.Menu";
/// Also written in `packaging/windows/build.ps1`.
const PUBLISHER: &str = "CN=Muunna, OID.2.25.311729368913984317654407730594956997722=1";

pub fn main(on: bool) -> i32 {
    let Ok(exe) = std::env::current_exe() else { return 1 };
    let folder = exe.parent().unwrap_or(Path::new("."));
    if !on {
        let _ = remove();
        let _ = std::fs::remove_file(folder.join("short-menu.txt"));
        return 0;
    }
    if !elevated() {
        // SAFETY: every string outlives the call. A refusal of the user is not an error: the full menu stays.
        unsafe { ShellExecuteW(None, w!("runas"), &HSTRING::from(exe.as_path()), w!("--short-menu"), PCWSTR::null(), SW_HIDE) };
        return 0;
    }
    if let Err(e) = add(folder) {
        dialogs::error(text::short_menu_failed(), &e.message());
        return 1;
    }
    // Tells the app that this menu is there, so that "Convert" does not appear twice.
    let _ = std::fs::write(folder.join("short-menu.txt"), "1");
    let _ = menu::register();
    restart_explorer();
    0
}

fn remove() -> Result<()> {
    let m = PackageManager::new()?;
    let found = m.FindPackagesByUserSecurityIdNamePublisher(&HSTRING::new(), &NAME.into(), &PUBLISHER.into())?;
    for p in found {
        check(m.RemovePackageAsync(&p.Id()?.FullName()?)?.join()?)?;
    }
    Ok(())
}

fn add(folder: &Path) -> Result<()> {
    remove()?;
    let o = AddPackageOptions::new()?;
    o.SetExternalLocationUri(&Uri::CreateUri(&HSTRING::from(folder))?)?;
    o.SetAllowUnsigned(true)?;
    let package = Uri::CreateUri(&HSTRING::from(folder.join("MuunnaMenu.msix").as_path()))?;
    check(PackageManager::new()?.AddPackageByUriAsync(&package, &o)?.join()?)
}

fn check(r: DeploymentResult) -> Result<()> {
    match r.ExtendedErrorCode()? {
        c if c.is_ok() => Ok(()),
        c => Err(windows::core::Error::new(c, r.ErrorText()?.to_string_lossy())),
    }
}

fn elevated() -> bool {
    let mut token = HANDLE::default();
    let mut e = TOKEN_ELEVATION::default();
    let mut n = 0;
    // SAFETY: the buffer is a TOKEN_ELEVATION of the size given; the handle is closed after its only use.
    unsafe {
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token).is_err() {
            return false;
        }
        let r = GetTokenInformation(token, TokenElevation, Some((&raw mut e).cast()), size_of::<TOKEN_ELEVATION>() as u32, &mut n);
        let _ = CloseHandle(token);
        r.is_ok() && e.TokenIsElevated != 0
    }
}

fn session(process: u32) -> Option<u32> {
    let mut s = 0;
    // SAFETY: plain call.
    unsafe { ProcessIdToSessionId(process, &mut s) }.is_ok().then_some(s)
}

/// Explorer only reads the new entry when it starts. Windows opens it again by itself.
fn restart_explorer() {
    // SAFETY: plain calls; every handle is closed after its last use.
    unsafe {
        let mine = session(GetCurrentProcessId());
        let Ok(list) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else { return };
        let mut p = PROCESSENTRY32W { dwSize: size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
        let mut more = Process32FirstW(list, &mut p).is_ok();
        while more {
            let end = p.szExeFile.iter().position(|c| *c == 0).unwrap_or(p.szExeFile.len());
            let name = String::from_utf16_lossy(&p.szExeFile[..end]);
            if name.eq_ignore_ascii_case("explorer.exe") && session(p.th32ProcessID) == mine {
                if let Ok(h) = OpenProcess(PROCESS_TERMINATE, false, p.th32ProcessID) {
                    // Any code but 1, which Windows takes for a wish to leave it closed.
                    let _ = TerminateProcess(h, u32::MAX);
                    let _ = CloseHandle(h);
                }
            }
            more = Process32NextW(list, &mut p).is_ok();
        }
        let _ = CloseHandle(list);
    }
}
