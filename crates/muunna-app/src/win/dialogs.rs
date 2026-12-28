//! Standard dialogs of Windows.

use std::path::{Path, PathBuf};
use windows::Win32::Foundation::HWND;
use windows::Win32::System::Com::*;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{HSTRING, Interface, Result};

pub fn error(title: &str, message: &str) {
    // SAFETY: both strings outlive the call.
    unsafe {
        MessageBoxW(None, &HSTRING::from(message), &HSTRING::from(title), MB_OK | MB_ICONWARNING | MB_SETFOREGROUND);
    }
}

/// Opens an address or a file with the program chosen by the user.
pub fn launch(what: &std::ffi::OsStr) {
    // SAFETY: the string outlives the call.
    unsafe { ShellExecuteW(None, windows::core::w!("open"), &HSTRING::from(what), None, None, SW_SHOWNORMAL) };
}

/// The window to attach dialogs to.
pub fn owner() -> isize {
    // SAFETY: no preconditions.
    unsafe { GetForegroundWindow().0 as isize }
}

/// Runs on a background thread, so that the window goes on drawing.
pub fn open(owner: isize, folder: bool) -> Vec<PathBuf> {
    let run = || -> Result<Vec<PathBuf>> {
        // SAFETY: COM is started on this thread and every object stays on it.
        unsafe {
            CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE).ok()?;
            let d: IFileOpenDialog = CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER)?;
            let kind = if folder { FOS_PICKFOLDERS } else { FOS_ALLOWMULTISELECT | FOS_FILEMUSTEXIST };
            d.SetOptions(d.GetOptions()? | kind | FOS_FORCEFILESYSTEM)?;
            d.Show(Some(HWND(owner as _)))?;
            let items = d.GetResults()?;
            paths(&items)
        }
    };
    // Closing the dialog is reported as an error: it simply means no file.
    run().unwrap_or_default()
}

/// SAFETY: COM must be initialised on this thread.
pub unsafe fn paths(items: &IShellItemArray) -> Result<Vec<PathBuf>> {
    let mut out = Vec::new();
    unsafe {
        for i in 0..items.GetCount()? {
            let name = items.GetItemAt(i)?.GetDisplayName(SIGDN_FILESYSPATH)?;
            out.push(PathBuf::from(name.to_string()?));
            CoTaskMemFree(Some(name.0 as _));
        }
    }
    Ok(out)
}

/// Opens File Explorer with the file selected.
pub fn reveal(path: &Path) {
    let run = || -> Result<()> {
        // SAFETY: the list is freed after its only use.
        unsafe {
            let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
            let item: IShellItem = SHCreateItemFromParsingName(&HSTRING::from(path), None)?;
            let list = SHGetIDListFromObject(&item.cast::<windows::core::IUnknown>()?)?;
            let r = SHOpenFolderAndSelectItems(list, None, 0);
            CoTaskMemFree(Some(list as _));
            r
        }
    };
    let _ = run();
}
